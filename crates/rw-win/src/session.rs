//! Finds out who is signed in and starts programs in their session.

use std::{
    ffi::OsStr,
    fs::File,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
};

use windows::{
    Win32::{
        Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0},
        Security::SECURITY_ATTRIBUTES,
        Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType},
        System::{
            Console::{GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle},
            Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock},
            Pipes::CreatePipe,
            RemoteDesktop::{
                WTSActive, WTSEnumerateSessionsW, WTSFreeMemory, WTSGetActiveConsoleSessionId,
                WTSQueryUserToken,
            },
            Threading::{
                CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, CreateProcessW,
                DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, INFINITE,
                InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_INFORMATION, STARTF_USESTDHANDLES,
                STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
            },
        },
    },
    core::{PCWSTR, PWSTR},
};

use crate::{Doing, WinError, wide};

/// The rights of a signed-in user. Only the service may ask for them.
pub struct UserToken(OwnedHandle);

/// The session that someone is using right now: the one at the PC itself if
/// there is one, or else one over Remote Desktop. `None` at the sign-in screen.
pub fn in_use() -> Option<u32> {
    let mut list = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: Windows fills `list` with `count` entries, which are copied before
    // the memory is given back.
    unsafe {
        WTSEnumerateSessionsW(None, 0, 1, &mut list, &mut count).ok()?;
        let sessions = std::slice::from_raw_parts(list, count as usize);
        let active: Vec<u32> = sessions
            .iter()
            .filter(|session| session.State == WTSActive)
            .map(|session| session.SessionId)
            .collect();
        WTSFreeMemory(list.cast());
        let here = WTSGetActiveConsoleSessionId();
        active.iter().find(|session| **session == here).or(active.first()).copied()
    }
}
