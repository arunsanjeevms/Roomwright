//! The standard Windows dialogs for picking files and folders.
//!
//! Each opens on a thread of its own, so live pictures keep moving behind it.

use std::{path::PathBuf, thread};

use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
        },
        UI::{
            Input::KeyboardAndMouse::GetActiveWindow,
            Shell::{
                Common::COMDLG_FILTERSPEC, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog,
                FileSaveDialog, IFileDialog, SIGDN_FILESYSPATH,
            },
            WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW},
        },
    },
    core::PCWSTR,
};

use crate::{Doing, WinError, wide};

#[derive(Clone, Debug)]
pub enum Pick {
    /// Where to save. The person confirms before a file is replaced.
    Save {
        suggested_name: String,
    },
    Open,
    Folder,
}

#[derive(Clone, Debug)]
pub struct FileDialog {
    pub pick: Pick,
    pub title: String,
    /// What kind of file, such as "Enrolment file" and "rwenrol". Ignored for
    /// folders.
    pub kind: Option<(String, String)>,
}

/// Shows a message in a plain Windows box and waits until it is closed. It works
/// even when the program's own windows can't open.
pub fn tell(title: &str, text: &str) {
    let (title, text) = (wide(title), wide(text));
    // SAFETY: both texts end with a zero and outlive the call.
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
        )
    };
}
