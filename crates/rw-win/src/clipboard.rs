//! Text on the clipboard.

use std::time::Duration;

use windows::Win32::{
    Foundation::{GlobalFree, HANDLE, HGLOBAL},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
            OpenClipboard, SetClipboardData,
        },
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
        Ole::CF_UNICODETEXT,
    },
};

use crate::{Doing, WinError, wide};

/// The clipboard is closed again when this goes away.
struct Open;

impl Open {
    fn new() -> Result<Self, WinError> {
        // Another program may be using it for a moment.
        for _ in 0..20 {
            // SAFETY: no window is named, so there is nothing to keep alive.
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Self);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // SAFETY: as above.
        unsafe { OpenClipboard(None) }.doing("opening the clipboard")?;
        Ok(Self)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: it was opened by this thread.
        let _ = unsafe { CloseClipboard() };
    }
}
