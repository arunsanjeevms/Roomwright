//! Programs that end when Windows asks them to.

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::Threading::GetCurrentThreadId,
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{EnumThreadWindows, GetClassNameW, WM_CLOSE, WM_NCDESTROY},
        },
    },
    core::BOOL,
};

/// The window that winit, which runs our event loops, keeps for itself. Whatever
/// other threads want from the interface thread arrives there.
const HIDDEN_WINDOW: &str = "Winit Thread Event Target";
/// Tells our handler apart from others on the same window.
const HANDLER: usize = 0x5257;

/// Keeps this thread's event loop reachable while the program closes. Call it as
/// soon as the loop exists. `false` means that it has no such window.
///
/// Task Manager and `taskkill` end a program by asking all its windows to close.
/// winit's hidden one would obey. The request to end the loop could then never
/// arrive, and the program would run on without any window.
pub fn protect_event_loop() -> bool {
    let mut hidden = HWND::default();
    // SAFETY: `find` gets a pointer to `hidden`, which outlives the call.
    // The handler is a plain function, so it exists as long as the program.
    unsafe {
        let found = LPARAM(&raw mut hidden as isize);
        // The result only says whether `find` stopped early.
        let _ = EnumThreadWindows(GetCurrentThreadId(), Some(find), found);
        !hidden.is_invalid() && SetWindowSubclass(hidden, Some(stay), HANDLER, 0).as_bool()
    }
}

/// Stops at the hidden window and leaves its handle in the `HWND` behind `found`.
unsafe extern "system" fn find(window: HWND, found: LPARAM) -> BOOL {
    let mut class = [0; 64];
    // SAFETY: Windows checks the handle and knows the length of the buffer.
    let length = unsafe { GetClassNameW(window, &mut class) };
    let class = String::from_utf16_lossy(&class[..usize::try_from(length).unwrap_or(0)]);
    if class != HIDDEN_WINDOW {
        return true.into();
    }
    // SAFETY: `protect_event_loop` passes a pointer to its own `HWND`.
    unsafe { *(found.0 as *mut HWND) = window };
    false.into()
}

unsafe extern "system" fn stay(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    handler: usize,
    _: usize,
) -> LRESULT {
    match message {
        WM_CLOSE => return LRESULT(0),
        // SAFETY: takes off exactly the handler that is running.
        WM_NCDESTROY => drop(unsafe { RemoveWindowSubclass(window, Some(stay), handler) }),
        _ => {}
    }
    // SAFETY: passes on what Windows handed over.
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use windows::{
        Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, IsWindow, RegisterClassW, SendMessageW,
            WINDOW_EX_STYLE, WNDCLASSW, WS_OVERLAPPED,
        },
        core::PCWSTR,
    };

    use super::*;
    use crate::wide;

    /// Never shown. Like any window, it is destroyed when it is asked to close.
    fn window(class: &str) -> HWND {
        unsafe extern "system" fn usual(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            // SAFETY: passes on what Windows handed over.
            unsafe { DefWindowProcW(w, m, wp, lp) }
        }
        let name = wide(class);
        let name = PCWSTR(name.as_ptr());
        let class =
            WNDCLASSW { lpfnWndProc: Some(usual), lpszClassName: name, ..Default::default() };
        // SAFETY: the name outlives both calls.
        unsafe {
            RegisterClassW(&class);
            let (plain, style) = (WINDOW_EX_STYLE(0), WS_OVERLAPPED);
            CreateWindowExW(plain, name, name, style, 0, 0, 0, 0, None, None, None, None).unwrap()
        }
    }

    fn is_open_after_a_close_request(window: HWND) -> bool {
        // SAFETY: Windows checks the handle.
        unsafe {
            SendMessageW(window, WM_CLOSE, None, None);
            IsWindow(Some(window)).as_bool()
        }
    }

    #[test]
    fn only_the_hidden_window_ignores_a_close_request() {
        assert!(!protect_event_loop(), "this thread has no window yet");
        let (hidden, other) = (window(HIDDEN_WINDOW), window("Roomwright test window"));
        assert!(protect_event_loop());

        assert!(is_open_after_a_close_request(hidden));
        assert!(!is_open_after_a_close_request(other));
        // The loop still gets rid of it in its own way.
        // SAFETY: the window belongs to this thread.
        unsafe {
            DestroyWindow(hidden).unwrap();
            assert!(!IsWindow(Some(hidden)).as_bool());
        }
    }
}
