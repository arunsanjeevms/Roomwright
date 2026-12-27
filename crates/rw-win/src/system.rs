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
