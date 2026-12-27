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
}
