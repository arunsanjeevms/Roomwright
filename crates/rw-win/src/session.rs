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

/// Whoever is signed in to a session. `None` in a program that isn't allowed to
/// ask, and for a session that has just ended.
pub fn user_of(session: u32) -> Option<UserToken> {
    let mut token = HANDLE::default();
    // SAFETY: the token is owned by the value returned and closed with it.
    unsafe {
        WTSQueryUserToken(session, &mut token).ok()?;
        Some(UserToken(OwnedHandle::from_raw_handle(token.0)))
    }
}

/// The pipes that a program started with [`start`] was given, to read from and
/// to write to. Only the first call gets them.
pub fn inherited_pipes() -> Option<(File, File)> {
    let take = |which| {
        // SAFETY: the handle is this program's own. Taking it out of its place
        // first means that nothing else will use or close it.
        unsafe {
            let handle = GetStdHandle(which).ok().filter(|handle| !handle.is_invalid())?;
            let is_pipe = GetFileType(handle) == FILE_TYPE_PIPE;
            is_pipe.then(|| {
                let _ = SetStdHandle(which, HANDLE::default());
                File::from(OwnedHandle::from_raw_handle(handle.0))
            })
        }
    };
    Some((take(STD_INPUT_HANDLE)?, take(STD_OUTPUT_HANDLE)?))
}

/// A program started here, and the pipes to it. It ends when this is dropped.
pub struct Child {
    process: OwnedHandle,
    /// What the program writes.
    pub output: Option<File>,
    /// What the program reads.
    pub input: Option<File>,
}

impl Child {
    /// Waits until the program has ended.
    pub fn wait(&self) {
        // SAFETY: the handle is open for as long as `self` is.
        unsafe { WaitForSingleObject(HANDLE(self.process.as_raw_handle()), INFINITE) };
    }

    pub fn is_running(&self) -> bool {
        // SAFETY: as above.
        unsafe { WaitForSingleObject(HANDLE(self.process.as_raw_handle()), 0) != WAIT_OBJECT_0 }
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        // Hanging up lets the program finish by itself, which it does at once.
        (self.input, self.output) = (None, None);
        // SAFETY: the handle is open for as long as `self` is.
        unsafe {
            let process = HANDLE(self.process.as_raw_handle());
            if WaitForSingleObject(process, 2000) != WAIT_OBJECT_0 {
                let _ = TerminateProcess(process, 1);
            }
        }
    }
}
