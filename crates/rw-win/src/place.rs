//! Puts Roomwright's own windows where they belong.

use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW,
        SetWindowLongPtrW, SetWindowPos, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    },
};

use crate::{Doing, WinError};

/// Position and size in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// Puts a window on top of all others, without taking the keyboard away from
/// what someone is typing in and without a button on the taskbar.
///
/// `window` is the number Windows gave it. One that is gone gives an error.
pub fn on_top(window: isize, area: Area) -> Result<(), WinError> {
    let window = HWND(window as *mut _);
    // SAFETY: Windows checks the handle, and no memory is passed.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let quiet = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0 as isize;
        if style & quiet != quiet {
            SetWindowLongPtrW(window, GWL_EXSTYLE, style | quiet);
        }
        let Area { left, top, width, height } = area;
        let how = SWP_NOACTIVATE | SWP_SHOWWINDOW;
        SetWindowPos(window, Some(HWND_TOPMOST), left, top, width, height, how)
            .doing("placing a window")
    }
}
