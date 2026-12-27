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
