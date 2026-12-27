//! The mouse pointer as GDI knows it, which is always up to date.

use rw_proto::MonitorInfo;
use windows::{
    Win32::{
        Foundation::{E_FAIL, POINT},
        Graphics::Gdi::{BITMAP, GetObjectW, HBITMAP},
        UI::WindowsAndMessaging::{
            CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetIconInfo, HCURSOR,
            ICONINFO,
        },
    },
    core::{Owned, Result},
};

use super::{
    bitmap::{Bitmap, Canvas},
    image::{Image, Turn},
};
use crate::{BYTES_PER_PIXEL, Frame, frame::Area};

pub struct Cursor {
    handle: HCURSOR,
    /// The point that clicks, on the desktop.
    tip: (i32, i32),
    /// The top left corner of what is drawn.
    corner: (i32, i32),
    width: u32,
    height: u32,
}
