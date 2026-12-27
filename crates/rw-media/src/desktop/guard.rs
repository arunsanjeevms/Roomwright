//! Decides whether Windows may be showing a sign-in screen or an administrator
//! prompt.
//!
//! It asks about the desktop this program is already on, the session, and the
//! window in front. Nothing here opens another desktop or switches to one, and
//! nothing elsewhere in this crate may either.

use windows::{
    Win32::{
        Foundation::{HANDLE, HWND},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            RemoteDesktop::{
                WTS_CURRENT_SESSION, WTS_SESSIONSTATE_UNLOCK, WTSFreeMemory, WTSINFOEXW,
                WTSQuerySessionInformationW, WTSSessionInfoEx,
            },
            StationsAndDesktops::{
                GetThreadDesktop, GetUserObjectInformationW, HDESK, UOI_IO, UOI_NAME,
                USER_OBJECT_INFORMATION_INDEX,
            },
            SystemInformation::GetSystemDirectoryW,
            Threading::{
                GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
        UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, IsWindowVisible},
    },
    core::{BOOL, Owned, PWSTR, Result},
};

/// The desktop that programs run on. Sign-in and prompts have their own.
const ORDINARY_DESKTOP: &str = "Default";
const PROMPT_PROGRAM: &str = "consent.exe";
const LONGEST_PATH: usize = 1024;

#[derive(Default)]
pub struct Guard {
    /// The window last seen in front. Looking up its program again and again
    /// would be slow.
    front: Option<Window>,
    prompt: Option<Window>,
}
