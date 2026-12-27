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

/// For data that belongs to the PC, whoever is signed in.
pub fn program_data() -> Result<PathBuf, WinError> {
    known(&FOLDERID_ProgramData).doing("finding the folder for shared program data")
}

#[derive(Debug, thiserror::Error)]
pub enum PrivateFolderError {
    #[error(transparent)]
    Windows(#[from] WinError),
    #[error("{path}: {source}")]
    File { path: PathBuf, source: io::Error },
    /// Someone may have put it there to read or change what we keep in it.
    #[error(
        "{} was not made by an administrator. Look at what is in it, then delete it",
        path.display()
    )]
    NotOurs { path: PathBuf },
}

/// Makes a folder that only administrators and Windows itself can open. One that
/// is there already is used only if one of them made it.
///
/// The folder above it has to be protected as well, or it could be swapped.
pub fn keep_private(path: &Path) -> Result<(), PrivateFolderError> {
    // The owner, then full access for Windows and for administrators, handed down
    // to everything inside and with nothing inherited from above.
    let rules = Descriptor::parse(w!("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"))?;
    let name = wide(path);
    let name = PCWSTR(name.as_ptr());
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: rules.0.0,
        bInheritHandle: false.into(),
    };
    // SAFETY: the name ends in a zero, and `rules` outlives the call.
    match unsafe { CreateDirectoryW(name, Some(&attributes)) } {
        Err(error) if error.code() == ERROR_ALREADY_EXISTS.to_hresult() => {}
        created => return Ok(created.doing("making a private folder")?),
    }
    let not_ours = || PrivateFolderError::NotOurs { path: path.into() };
    let found = fs::symlink_metadata(path)
        .map_err(|source| PrivateFolderError::File { path: path.into(), source })?;
    let is_link = found.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0;
    if !found.is_dir() || is_link || !is_owned_by_administrators(name)? {
        return Err(not_ours());
    }
    let what = DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
    // SAFETY: as above.
    unsafe { SetFileSecurityW(name, what, rules.0) }.ok().doing("protecting a private folder")?;
    Ok(())
}
