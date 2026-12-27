//! Captures a monitor with DXGI Desktop Duplication.

use std::time::Duration;

use rw_proto::MonitorInfo;
use windows::{
    Win32::{
        Foundation::{E_FAIL, HMODULE, POINT},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::{
                D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
                D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
                ID3D11Texture2D,
            },
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_NOT_FOUND,
                DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_POINTER_SHAPE_INFO,
                IDXGIAdapter1, IDXGIFactory1, IDXGIOutput, IDXGIOutput1, IDXGIOutputDuplication,
                IDXGIResource,
            },
        },
    },
    core::{Interface, Result},
};

use super::{
    CapturePath,
    cursor::Cursor,
    engine::Capture,
    image::{Image, Turn},
    monitors::device_name,
    pointer::Shape,
};
use crate::{BYTES_PER_PIXEL, Frame};

/// What Windows has said about the pointer.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Nothing yet, which stays so until it moves.
    Unknown,
    /// It is hidden, or on another monitor.
    Elsewhere,
    /// Where its top left corner is on this monitor.
    At(i32, i32),
}

pub struct Duplication {
    monitor: MonitorInfo,
    output: IDXGIOutputDuplication,
    context: ID3D11DeviceContext,
    /// The newest picture, where the CPU can read it.
    copy: ID3D11Texture2D,
    /// As stored, which for a monitor on its side is lying down.
    size: (u32, u32),
    turn: Turn,
    has_picture: bool,
    /// Whether Windows is still waiting to get a frame back.
    holds_frame: bool,
    pointer: Option<Shape>,
    pointer_at: Place,
}

impl Duplication {
    pub fn open(monitor: &MonitorInfo) -> Result<Self> {
        let (adapter, output) = find_output(&monitor.name)?;
        let (device, context) = create_device(&adapter)?;
        // SAFETY: the device is on the graphics card that the monitor belongs to.
        let output = unsafe { output.DuplicateOutput(&device)? };
        // SAFETY: the call has no preconditions.
        let turn = Turn::from(unsafe { output.GetDesc() }.Rotation);
        let size = turn.swap_sides((monitor.width, monitor.height));
        Ok(Self {
            monitor: monitor.clone(),
            output,
            context,
            copy: create_copy(&device, size)?,
            size,
            turn,
            has_picture: false,
            holds_frame: false,
            pointer: None,
            pointer_at: Place::Unknown,
        })
    }

    /// Hands the last frame back. Windows recommends to do this only just before
    /// asking for the next, which saves it from updating a picture nobody needs.
    fn release(&mut self) -> Result<()> {
        if std::mem::take(&mut self.holds_frame) {
            // SAFETY: there is a frame to hand back.
            unsafe { self.output.ReleaseFrame()? };
        }
        Ok(())
    }

    fn acquire(
        &mut self,
        wait: Duration,
    ) -> Result<Option<(DXGI_OUTDUPL_FRAME_INFO, Option<IDXGIResource>)>> {
        self.release()?;
        // Rounding down would turn the last moment of a wait into a busy loop.
        let wait = u32::try_from(wait.as_micros().div_ceil(1000)).unwrap_or(u32::MAX);
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut picture = None;
        // SAFETY: both pointers are valid, and no frame is being held.
        match unsafe { self.output.AcquireNextFrame(wait, &mut info, &mut picture) } {
            Err(error) if error.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
            result => result?,
        }
        self.holds_frame = true;
        Ok(Some((info, picture)))
    }

    fn copy_picture(&self, picture: Option<IDXGIResource>) -> Result<()> {
        let picture: ID3D11Texture2D = picture.ok_or(DXGI_ERROR_ACCESS_LOST)?.cast()?;
        let mut found = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `found` is writable.
        unsafe { picture.GetDesc(&mut found) };
        if (found.Width, found.Height) != self.size || found.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            // The resolution has just changed. Starting over will find the new one.
            return Err(DXGI_ERROR_ACCESS_LOST.into());
        }
        // SAFETY: both textures are on the same device, and have one size and format.
        unsafe { self.context.CopyResource(&self.copy, &picture) };
        Ok(())
    }

    /// Returns whether the pointer looks any different.
    fn update_pointer(&mut self, info: &DXGI_OUTDUPL_FRAME_INFO) -> Result<bool> {
        if info.LastMouseUpdateTime == 0 {
            return Ok(false);
        }
        let POINT { x, y } = info.PointerPosition.Position;
        let is_here = info.PointerPosition.Visible.as_bool();
        let at = if is_here { Place::At(x, y) } else { Place::Elsewhere };
        let has_moved = std::mem::replace(&mut self.pointer_at, at) != at;
        let has_new_shape = info.PointerShapeBufferSize > 0;
        if has_new_shape {
            self.pointer = self.read_shape(info.PointerShapeBufferSize)?;
        }
        Ok(has_moved || (has_new_shape && is_here))
    }

    /// Draws the pointer the way GDI knows it, if it is on this monitor.
    fn draw_resting_pointer(&self, target: &mut Frame, at: (u32, u32)) -> Result<()> {
        match Cursor::now()? {
            Some(cursor) if cursor.is_on(&self.monitor) => {
                let corner = (self.monitor.left - at.0 as i32, self.monitor.top - at.1 as i32);
                cursor.draw_into(target, corner)
            }
            _ => Ok(()),
        }
    }

    fn read_shape(&self, size: u32) -> Result<Option<Shape>> {
        let mut data = vec![0u8; size as usize];
        let mut info = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();
        let mut needed = 0;
        let buffer = data.as_mut_ptr().cast();
        // SAFETY: a frame is being held, and `buffer` points to `size` bytes.
        unsafe { self.output.GetFramePointerShape(size, buffer, &mut needed, &mut info)? };
        Ok(Shape::read(&info, &data))
    }
}

impl Capture for Duplication {
    fn refresh(&mut self, wait: Duration) -> Result<bool> {
        let Some((info, picture)) = self.acquire(wait)? else {
            return Ok(false);
        };
        let pointer_changed = self.update_pointer(&info)?;
        // Without a time, only the pointer changed, and the picture may even be
        // blank if it is the first.
        if info.LastPresentTime != 0 {
            self.copy_picture(picture)?;
            self.has_picture = true;
            return Ok(true);
        }
        Ok(pointer_changed && self.has_picture)
    }

    fn draw_picture(&self, target: &mut Frame, at: (u32, u32)) -> Result<()> {
        let (width, height) = self.size;
        let mapped = Mapped::new(&self.context, &self.copy)?;
        let pitch = mapped.memory.RowPitch as usize;
        let length = pitch * (height as usize - 1) + width as usize * BYTES_PER_PIXEL;
        // SAFETY: the memory holds `height` rows, and stays readable until `mapped`
        // is dropped. The last row may end without padding.
        let pixels = unsafe { std::slice::from_raw_parts(mapped.memory.pData.cast(), length) };
        Image { pixels, pitch, width, height, turn: self.turn }.draw(target, at);
        Ok(())
    }

    fn draw_pointer(&self, target: &mut Frame, (left, top): (u32, u32)) {
        match (self.pointer_at, &self.pointer) {
            (Place::Elsewhere, _) => {}
            (Place::At(x, y), Some(shape)) => {
                let at = (x.saturating_add_unsigned(left), y.saturating_add_unsigned(top));
                shape.draw(target, at);
            }
            // Without this, a pointer that rests would be missing. A pointer can
            // vanish at any moment, so failing to draw it means nothing.
            _ => _ = self.draw_resting_pointer(target, (left, top)),
        }
    }

    fn path(&self) -> CapturePath {
        CapturePath::Duplication
    }
}

impl Drop for Duplication {
    fn drop(&mut self) {
        // It may well have been lost already, and then there is nothing to do.
        _ = self.release();
    }
}

/// A texture's memory, which the graphics card can't use until this is dropped.
struct Mapped<'a> {
    context: &'a ID3D11DeviceContext,
    texture: &'a ID3D11Texture2D,
    memory: D3D11_MAPPED_SUBRESOURCE,
}

impl<'a> Mapped<'a> {
    fn new(context: &'a ID3D11DeviceContext, texture: &'a ID3D11Texture2D) -> Result<Self> {
        let mut memory = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: the texture was created to be read by the CPU.
        unsafe { context.Map(texture, 0, D3D11_MAP_READ, 0, Some(&mut memory))? };
        Ok(Self { context, texture, memory })
    }
}

impl Drop for Mapped<'_> {
    fn drop(&mut self) {
        // SAFETY: `new` mapped this texture, and the memory isn't used any more.
        unsafe { self.context.Unmap(self.texture, 0) };
    }
}

/// Finds a monitor on whichever graphics card it is connected to.
fn find_output(name: &str) -> Result<(IDXGIAdapter1, IDXGIOutput1)> {
    // SAFETY: the call has no preconditions.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
    for adapter in adapters(&factory) {
        for output in outputs(&adapter) {
            // SAFETY: the call has no preconditions.
            let description = unsafe { output.GetDesc()? };
            if device_name(&description.DeviceName) == name {
                return Ok((adapter.clone(), output.cast()?));
            }
        }
    }
    Err(DXGI_ERROR_NOT_FOUND.into())
}

fn adapters(factory: &IDXGIFactory1) -> impl Iterator<Item = IDXGIAdapter1> {
    // SAFETY: any number may be asked for. The first that doesn't exist is an error.
    (0..).map_while(|index| unsafe { factory.EnumAdapters1(index) }.ok())
}

fn outputs(adapter: &IDXGIAdapter1) -> impl Iterator<Item = IDXGIOutput> {
    // SAFETY: as above.
    (0..).map_while(|index| unsafe { adapter.EnumOutputs(index) }.ok())
}

fn create_device(adapter: &IDXGIAdapter1) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut device, mut context) = (None, None);
    // SAFETY: a given adapter needs the unknown driver type and no software module.
    // Both results are writable.
    unsafe {
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
    }
    device.zip(context).ok_or_else(|| E_FAIL.into())
}

fn create_copy(device: &ID3D11Device, (width, height): (u32, u32)) -> Result<ID3D11Texture2D> {
    let description = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..Default::default()
    };
    let mut texture = None;
    // SAFETY: the description is complete, and `texture` is writable.
    unsafe { device.CreateTexture2D(&description, None, Some(&mut texture))? };
    texture.ok_or_else(|| E_FAIL.into())
}
