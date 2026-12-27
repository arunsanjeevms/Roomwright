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

/// The text that was copied last. Empty if something else was copied.
pub fn text() -> Result<String, WinError> {
    let _open = Open::new()?;
    let format = u32::from(CF_UNICODETEXT.0);
    // SAFETY: the clipboard is open until `_open` goes away, and Windows keeps
    // the memory alive that long. Its size bounds what is read.
    unsafe {
        if IsClipboardFormatAvailable(format).is_err() {
            return Ok(String::new());
        }
        let memory = HGLOBAL(GetClipboardData(format).doing("reading the clipboard")?.0);
        let start = GlobalLock(memory).cast::<u16>();
        if start.is_null() {
            return Err(windows::core::Error::from_thread()).doing("reading the clipboard");
        }
        let letters = std::slice::from_raw_parts(start, GlobalSize(memory) / 2);
        let end = letters.iter().position(|letter| *letter == 0).unwrap_or(letters.len());
        let text = String::from_utf16_lossy(&letters[..end]);
        let _ = GlobalUnlock(memory);
        Ok(text)
    }
}

pub fn set_text(text: &str) -> Result<(), WinError> {
    let letters = wide(text);
    let _open = Open::new()?;
    // SAFETY: the memory is exactly as large as what is copied into it. Once
    // SetClipboardData succeeds it belongs to Windows; until then it is freed
    // here.
    unsafe {
        EmptyClipboard().doing("emptying the clipboard")?;
        let memory =
            GlobalAlloc(GMEM_MOVEABLE, letters.len() * 2).doing("making room for copied text")?;
        let start = GlobalLock(memory).cast::<u16>();
        if start.is_null() {
            let _ = GlobalFree(Some(memory));
            return Err(windows::core::Error::from_thread()).doing("making room for copied text");
        }
        start.copy_from_nonoverlapping(letters.as_ptr(), letters.len());
        let _ = GlobalUnlock(memory);
        let given = SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(memory.0)));
        if given.is_err() {
            let _ = GlobalFree(Some(memory));
        }
        given.map(|_| ()).doing("setting the clipboard")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "replaces what is on the real clipboard; only for the test PC"]
    fn text_survives_the_clipboard() {
        for example in ["", "Year 8", "Zoë 🙂\r\nsecond line"] {
            set_text(example).unwrap();
            assert_eq!(text().unwrap(), example);
        }
    }
}
