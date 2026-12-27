//! Memory that GDI can draw on.

use std::{ffi::c_void, ptr::NonNull};

use windows::{
    Win32::{
        Foundation::{E_FAIL, E_OUTOFMEMORY},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
            DIB_RGB_COLORS, DeleteDC, GdiFlush, HBITMAP, HDC, HGDIOBJ, SelectObject,
        },
    },
    core::{Owned, Result},
};

use crate::{BYTES_PER_PIXEL, frame::byte_len};

/// A BGRA bitmap, top row first, whose pixels can be used directly.
pub struct Bitmap {
    handle: Owned<HBITMAP>,
    pixels: NonNull<u8>,
    length: usize,
}

// SAFETY: a bitmap and its memory belong to the process, not to a thread. Only a
// canvas belongs to one, and it can't be sent anywhere.
unsafe impl Send for Bitmap {}

impl Bitmap {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        let length = byte_len(width, height).ok_or(E_OUTOFMEMORY)?;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                // A negative height puts the top row first.
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 8 * BYTES_PER_PIXEL as u16,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels: *mut c_void = std::ptr::null_mut();
        // SAFETY: both pointers are valid. The new bitmap is owned from the start.
        let handle = unsafe {
            Owned::new(CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut pixels, None, 0)?)
        };
        let pixels = NonNull::new(pixels.cast()).ok_or(E_FAIL)?;
        Ok(Self { handle, pixels, length })
    }

    pub fn pixels(&mut self) -> &mut [u8] {
        // SAFETY: the memory is as long as the size asked for and lives as long as
        // the bitmap. A canvas borrows the bitmap, so none exists now, and the
        // flush makes sure that what was drawn on earlier ones has arrived.
        unsafe {
            _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.pixels.as_ptr(), self.length)
        }
    }

    pub fn canvas(&mut self) -> Result<Canvas<'_>> {
        // SAFETY: the call has no preconditions.
        let context = unsafe { CreateCompatibleDC(None) };
        if context.is_invalid() {
            return Err(E_FAIL.into());
        }
        // SAFETY: both handles are valid, and the bitmap is in no other context.
        let previous = unsafe { SelectObject(context, (*self.handle).into()) };
        let canvas = Canvas { context, previous, _bitmap: self };
        if canvas.previous.is_invalid() { Err(E_FAIL.into()) } else { Ok(canvas) }
    }
}

/// Lets GDI draw on a bitmap, from the thread that asked for it.
pub struct Canvas<'a> {
    pub context: HDC,
    previous: HGDIOBJ,
    _bitmap: &'a mut Bitmap,
}

impl Drop for Canvas<'_> {
    fn drop(&mut self) {
        // SAFETY: the context is ours. Putting back what was in it first lets go of
        // the bitmap, which otherwise couldn't be deleted.
        unsafe {
            SelectObject(self.context, self.previous);
            _ = DeleteDC(self.context);
        }
    }
}
