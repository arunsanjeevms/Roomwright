//! Captures a monitor by copying the screen with GDI. It is slower than
//! duplication and has to find out for itself whether anything changed.

use std::time::{Duration, Instant};

use rw_proto::MonitorInfo;
use windows::{
    Win32::{
        Foundation::E_FAIL,
        Graphics::{
            Dxgi::DXGI_ERROR_WAIT_TIMEOUT,
            Gdi::{BitBlt, GetDC, HDC, ReleaseDC, SRCCOPY},
        },
    },
    core::Result,
};

use super::{
    CapturePath,
    bitmap::Bitmap,
    cursor::Cursor,
    engine::Capture,
    image::{Image, Turn},
};
use crate::{BYTES_PER_PIXEL, Frame};

/// Copying the screen more often than this would keep a CPU core busy.
const INTERVAL: Duration = Duration::from_millis(50);
/// After this long, it is worth finding out whether duplication works again.
const LIFETIME: Duration = Duration::from_secs(30);

pub struct GdiCapture {
    monitor: MonitorInfo,
    bitmap: Bitmap,
    picture: Vec<u8>,
    opened: Instant,
    looked: Option<Instant>,
}
