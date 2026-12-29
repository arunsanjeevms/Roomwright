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

/// The app that somebody is using.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppInFront {
    pub window: u64,
    /// What people call it.
    pub name: String,
    /// Its file, such as "notepad.exe".
    pub file: String,
}

/// Finds out which app is in front, under the name people know it by.
#[derive(Default)]
pub struct AppWatcher {
    names: HashMap<String, String>,
}

impl AppWatcher {
    /// `None` when no app is in front, or it can't be asked.
    pub fn in_front(&mut self) -> Option<AppInFront> {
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
        let file = Path::new(&path).file_name()?.to_string_lossy().into_owned();
        let name = self.names.entry(path).or_insert_with_key(|path| {
            let stem = || Path::new(path).file_stem().unwrap_or_default().to_string_lossy();
            description(path).unwrap_or_else(|| stem().into_owned())
        });
        Some(AppInFront { window: window.0 as u64, name: name.clone(), file })
    }
}

pub(crate) fn process_of(window: HWND) -> u32 {
    let mut process = 0;
    // SAFETY: `process` outlives the call. A window that is gone gives 0.
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    process
}

pub(crate) fn inner_process(frame: HWND) -> Option<u32> {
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

pub(crate) fn process_path(process: u32) -> Option<String> {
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

/// The name a program gives itself, such as "Notepad" for notepad.exe.
pub(crate) fn description(path: &str) -> Option<String> {
    names_in(path).0
}

/// What is written in the file of a program: the name it gives itself, and the name of
/// the product that it belongs to.
pub(crate) fn names_in(path: &str) -> (Option<String>, Option<String>) {
    texts(path, ["FileDescription", "ProductName"]).map_or((None, None), <[_; 2]>::into)
}

fn texts<const N: usize>(path: &str, names: [&str; N]) -> Option<[Option<String>; N]> {
    let file = wide(path);
    // SAFETY: `file` ends in a zero. The block is exactly as large as Windows
    // asked for, and every pointer into it is used while it is alive.
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(file.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut block = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(file.as_ptr()), None, size, block.as_mut_ptr().cast()).ok()?;

        let find = |what: &str| -> Option<(*const c_void, u32)> {
            let what = wide(what);
            let (mut value, mut length) = (std::ptr::null_mut(), 0);
            VerQueryValueW(block.as_ptr().cast(), PCWSTR(what.as_ptr()), &mut value, &mut length)
                .as_bool()
                .then_some((value.cast_const(), length))
                .filter(|(value, length)| !value.is_null() && *length > 0)
        };
        let (languages, length) = find("\\VarFileInfo\\Translation")?;
        if length < 4 {
            return None;
        }
        let [language, page] = languages.cast::<[u16; 2]>().read_unaligned();
        Some(names.map(|name| {
            let (text, length) =
                find(&format!("\\StringFileInfo\\{language:04x}{page:04x}\\{name}"))?;
            let text = std::slice::from_raw_parts(text.cast::<u16>(), length as usize);
            let text = String::from_utf16_lossy(text);
            let text = text.trim_end_matches('\0').trim();
            (!text.is_empty()).then(|| text.to_owned())
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_pc_and_user_have_names() {
        assert!(!computer_name().unwrap().is_empty());
        let user = user_name().unwrap();
        assert!(!user.is_empty() && !user.contains('\0'));
        assert!(idle_time() < Duration::from_secs(50 * 24 * 3600));
    }

    #[test]
    fn programs_are_known_by_their_own_name() {
        let windows = std::env::var("SystemRoot").unwrap();
        let name = description(&format!("{windows}\\System32\\cmd.exe")).unwrap();
        assert!(name.to_lowercase().contains("command"), "{name}");
        let (_, product) = names_in(&format!("{windows}\\System32\\cmd.exe"));
        assert!(product.unwrap().contains("Windows"));
        assert_eq!(names_in("C:\\nothing\\here.exe"), (None, None));
        assert_eq!(description(&format!("{windows}\\win.ini")), None);
    }

    #[test]
    fn a_process_can_be_traced_to_its_program() {
        let path = process_path(std::process::id()).unwrap();
        let own = std::env::current_exe().unwrap();
        assert_eq!(path.to_lowercase(), own.to_string_lossy().to_lowercase());
        assert_eq!(process_path(0), None);
    }
}
