//! Where Windows keeps things for the signed-in user.

use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, HLOCAL, LocalFree},
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
                SDDL_REVISION_1, SE_FILE_OBJECT,
            },
            DACL_SECURITY_INFORMATION, IsWellKnownSid, OWNER_SECURITY_INFORMATION,
            PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
            SetFileSecurityW, WinBuiltinAdministratorsSid, WinLocalSystemSid,
        },
        Storage::FileSystem::{CreateDirectoryW, FILE_ATTRIBUTE_REPARSE_POINT},
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_LocalAppData, FOLDERID_Pictures, FOLDERID_ProgramData, KF_FLAG_DEFAULT,
            SHGetKnownFolderPath,
        },
    },
    core::{GUID, PCWSTR, w},
};

use crate::{Doing, WinError, wide};

/// The user's Pictures folder, wherever it has been moved to.
pub fn pictures() -> Result<PathBuf, WinError> {
    known(&FOLDERID_Pictures).doing("finding the Pictures folder")
}

/// For data that belongs to this user on this PC.
pub fn local_app_data() -> Result<PathBuf, WinError> {
    known(&FOLDERID_LocalAppData).doing("finding the folder for program data")
}
