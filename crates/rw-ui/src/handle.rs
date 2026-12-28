//! What Windows calls a window.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// The number by which Windows knows this window. One that has only just been
/// opened doesn't have it yet, and one that is drawn off-screen never does.
pub fn handle_of(window: &slint::Window) -> Option<isize> {
    let handle = window.window_handle();
    match handle.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}
