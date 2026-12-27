//! Facts about this PC and whoever is using it.

use std::{collections::HashMap, ffi::c_void, path::Path, time::Duration};

use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM},
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::{
            SystemInformation::{
                ComputerNamePhysicalDnsHostname, GetComputerNameExW, GetTickCount,
            },
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
            WindowsProgramming::GetUserNameW,
        },
        UI::{
            Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
            WindowsAndMessaging::{
                EnumChildWindows, GetForegroundWindow, GetWindowThreadProcessId,
            },
        },
    },
    core::{BOOL, PCWSTR, PWSTR},
};

use crate::{Doing, WinError, wide};

pub fn computer_name() -> Result<String, WinError> {
    let mut buffer = [0u16; 256];
    let mut length = buffer.len() as u32;
    let text = PWSTR(buffer.as_mut_ptr());
    // SAFETY: `length` says how much room `buffer` has.
    unsafe { GetComputerNameExW(ComputerNamePhysicalDnsHostname, Some(text), &mut length) }
        .doing("reading the computer name")?;
    Ok(String::from_utf16_lossy(&buffer[..length as usize]))
}

/// The account this program runs as.
pub fn user_name() -> Result<String, WinError> {
    let mut buffer = [0u16; 257];
    let mut length = buffer.len() as u32;
    // SAFETY: `length` says how much room `buffer` has.
    unsafe { GetUserNameW(Some(PWSTR(buffer.as_mut_ptr())), &mut length) }
        .doing("reading the user name")?;
    // This count includes the final zero.
    Ok(String::from_utf16_lossy(&buffer[..(length as usize).saturating_sub(1)]))
}

/// How long ago the keyboard or mouse was last used in this session.
pub fn idle_time() -> Duration {
    let mut info =
        LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, ..LASTINPUTINFO::default() };
    // SAFETY: `info` has the size it claims.
    let (known, now) = unsafe { (GetLastInputInfo(&mut info).as_bool(), GetTickCount()) };
    // The counter starts over every 49 days, which wrapping handles.
    let idle = if known { now.wrapping_sub(info.dwTime) } else { 0 };
    Duration::from_millis(u64::from(idle))
}

/// Finds out which app is in front, under the name people know it by.
#[derive(Default)]
pub struct AppWatcher {
    names: HashMap<String, String>,
}

impl AppWatcher {
    /// `None` when no app is in front, or it can't be asked.
    pub fn in_front(&mut self) -> Option<String> {
        // SAFETY: takes no arguments, and a null window is handled below.
        let window = unsafe { GetForegroundWindow() };
        if window.is_invalid() {
            return None;
        }
        let mut path = process_path(process_of(window))?;
        // Store apps sit inside a frame that belongs to Windows.
        if path.to_lowercase().ends_with("\\applicationframehost.exe") {
            path = process_path(inner_process(window)?)?;
        }
        if let Some(name) = self.names.get(&path) {
            return Some(name.clone());
        }
        let name = description(&path).or_else(|| {
            Path::new(&path).file_stem().map(|stem| stem.to_string_lossy().into_owned())
        })?;
        self.names.insert(path, name.clone());
        Some(name)
    }
}

fn process_of(window: HWND) -> u32 {
    let mut process = 0;
    // SAFETY: `process` outlives the call. A window that is gone gives 0.
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    process
}

fn inner_process(frame: HWND) -> Option<u32> {
    struct Search {
        frame: u32,
        found: Option<u32>,
    }
    unsafe extern "system" fn visit(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: `search` is the pointer passed to EnumChildWindows below, which
        // returns before the value goes away.
        let search = unsafe { &mut *(search.0 as *mut Search) };
        let process = process_of(window);
        if process != 0 && process != search.frame {
            search.found = Some(process);
        }
        BOOL::from(search.found.is_none())
    }
    let mut search = Search { frame: process_of(frame), found: None };
    // SAFETY: the callback only uses `search` during this call.
    let _ = unsafe { EnumChildWindows(Some(frame), Some(visit), LPARAM(&raw mut search as isize)) };
    search.found
}

fn process_path(process: u32) -> Option<String> {
    if process == 0 {
        return None;
    }
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: the handle is closed before returning, and `length` says how much
    // room `buffer` has.
    let read = unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let text = PWSTR(buffer.as_mut_ptr());
        let read = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, text, &mut length);
        let _ = CloseHandle(handle);
        read
    };
    read.ok()?;
    Some(String::from_utf16_lossy(&buffer[..length as usize]))
}
