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
        System::{
            Com::CoTaskMemFree, Environment::ExpandEnvironmentStringsW,
            SystemInformation::GetSystemWindowsDirectoryW,
        },
        UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData,
            FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_ProgramData,
            FOLDERID_ProgramFiles, FOLDERID_Programs, FOLDERID_Videos, KF_FLAG_DEFAULT,
            SHGetKnownFolderPath,
        },
    },
    core::{GUID, PCWSTR, w},
};

use crate::{Doing, WinError, wide};

/// The folder of Windows itself. Unlike `%SystemRoot%`, nobody can make programs
/// believe that it is another one.
pub fn windows() -> PathBuf {
    let mut buffer = [0; 260];
    // SAFETY: Windows knows the length of the buffer.
    let length = unsafe { GetSystemWindowsDirectoryW(Some(&mut buffer)) } as usize;
    String::from_utf16_lossy(buffer.get(..length).unwrap_or_default()).into()
}

/// The user's Pictures folder, wherever it has been moved to.
pub fn pictures() -> Result<PathBuf, WinError> {
    known(&FOLDERID_Pictures).doing("finding the Pictures folder")
}

/// For data that belongs to this user on this PC.
pub fn local_app_data() -> Result<PathBuf, WinError> {
    known(&FOLDERID_LocalAppData).doing("finding the folder for program data")
}

/// Where this user's own programs belong.
pub fn programs() -> Result<PathBuf, WinError> {
    Ok(local_app_data()?.join("Programs"))
}

/// Where programs for everybody belong. Only administrators can change anything there.
pub fn program_files() -> Result<PathBuf, WinError> {
    known(&FOLDERID_ProgramFiles).doing("finding the folder for programs")
}

/// The folder that has all the others of this user in it.
pub fn profile() -> Result<PathBuf, WinError> {
    known(&FOLDERID_Profile).doing("finding the user's folder")
}

/// Holds this user's shortcuts in the Start menu.
pub fn start_menu() -> Result<PathBuf, WinError> {
    known(&FOLDERID_Programs).doing("finding the Start menu")
}

pub fn desktop() -> Result<PathBuf, WinError> {
    known(&FOLDERID_Desktop).doing("finding the desktop")
}

pub fn documents() -> Result<PathBuf, WinError> {
    known(&FOLDERID_Documents).doing("finding the Documents folder")
}

pub fn downloads() -> Result<PathBuf, WinError> {
    known(&FOLDERID_Downloads).doing("finding the Downloads folder")
}

pub fn music() -> Result<PathBuf, WinError> {
    known(&FOLDERID_Music).doing("finding the Music folder")
}

pub fn videos() -> Result<PathBuf, WinError> {
    known(&FOLDERID_Videos).doing("finding the Videos folder")
}

/// For data that belongs to the PC, whoever is signed in.
pub fn program_data() -> Result<PathBuf, WinError> {
    known(&FOLDERID_ProgramData).doing("finding the folder for shared program data")
}

/// Puts folders in the place of names such as `%USERPROFILE%`. One that doesn't exist
/// stays as it is.
pub fn filled_in(text: &str) -> String {
    let source = wide(text);
    let mut buffer = vec![0; 32 * 1024];
    // SAFETY: the text ends in a zero, and Windows knows the length of the buffer.
    let length =
        unsafe { ExpandEnvironmentStringsW(PCWSTR(source.as_ptr()), Some(&mut buffer)) as usize };
    // The length includes the zero at the end, and is 0 or too long if it failed.
    match length.checked_sub(1).and_then(|length| buffer.get(..length)) {
        Some(filled) => String::from_utf16_lossy(filled),
        None => text.to_owned(),
    }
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

/// Lets only administrators and Windows itself change the programs in a folder, and
/// everybody run them. Otherwise whoever installed them could still replace them after
/// they have stopped being an administrator. Needs an administrator.
pub fn keep_programs(folder: &Path) -> Result<(), PrivateFolderError> {
    let what = "protecting the programs";
    let for_folder =
        Descriptor::parse(w!("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)"))?;
    let for_file = Descriptor::parse(w!("O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x1200a9;;;BU)"))?;
    protect(folder, &for_folder).doing(what)?;
    let failed = |source| PrivateFolderError::File { path: folder.into(), source };
    for entry in fs::read_dir(folder).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        if entry.file_type().map_err(failed)?.is_file() {
            protect(&entry.path(), &for_file).doing(what)?;
        }
    }
    Ok(())
}

/// Gives a file or folder another owner and other rules, and takes nothing from the
/// folder above it.
fn protect(path: &Path, rules: &Descriptor) -> windows::core::Result<()> {
    let name = wide(path);
    let what = OWNER_SECURITY_INFORMATION
        | DACL_SECURITY_INFORMATION
        | PROTECTED_DACL_SECURITY_INFORMATION;
    // SAFETY: the name ends in a zero, and `rules` outlives the call.
    unsafe { SetFileSecurityW(PCWSTR(name.as_ptr()), what, rules.0) }.ok()
}

fn is_owned_by_administrators(name: PCWSTR) -> Result<bool, WinError> {
    let (mut owner, mut descriptor) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
    // SAFETY: `owner` points into `descriptor`, which is freed only after it has
    // been looked at.
    unsafe {
        GetNamedSecurityInfoW(
            name,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            &mut descriptor,
        )
        .ok()
        .doing("finding out who made a folder")?;
        let _descriptor = Descriptor(descriptor);
        Ok(IsWellKnownSid(owner, WinBuiltinAdministratorsSid).as_bool()
            || IsWellKnownSid(owner, WinLocalSystemSid).as_bool())
    }
}

/// Who may do what, in memory that Windows handed out.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Descriptor {
    fn parse(rules: PCWSTR) -> Result<Self, WinError> {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the text ends in a zero, and the result is owned right away.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                rules,
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
        }
        .doing("reading access rules")?;
        Ok(Self(descriptor))
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: the memory came from Windows, and nothing uses it any more.
        unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

fn known(folder: &GUID) -> windows::core::Result<PathBuf> {
    // SAFETY: Windows returns text that ends with a zero and that we must free.
    unsafe {
        let text = SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None)?;
        let path = PathBuf::from(String::from_utf16_lossy(text.as_wide()));
        CoTaskMemFree(Some(text.as_ptr().cast()));
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_folders_are_full_paths() {
        assert!(pictures().unwrap().is_absolute());
        assert!(local_app_data().unwrap().is_dir());
        assert!(program_data().unwrap().is_dir());
        assert!(program_files().unwrap().is_dir());
        assert!(start_menu().unwrap().is_dir());
        for folder in [desktop(), documents(), downloads(), music(), videos()] {
            assert!(folder.unwrap().is_absolute());
        }
    }

    #[test]
    fn names_of_folders_are_filled_in() {
        let root = std::env::var("SystemRoot").unwrap();
        assert_eq!(filled_in(r"%SystemRoot%\win.ini"), format!(r"{root}\win.ini"));
        assert_eq!(filled_in("%no such name% 100%"), "%no such name% 100%");
        assert_eq!(windows().to_string_lossy().to_lowercase(), root.to_lowercase());
    }

    /// Making a private folder needs an administrator, but refusing somebody
    /// else's doesn't.
    #[test]
    fn a_folder_made_by_someone_else_is_not_trusted() {
        let folder = tempfile::tempdir().unwrap();
        let name = wide(folder.path());
        if is_owned_by_administrators(PCWSTR(name.as_ptr())).unwrap() {
            return; // These tests run as an administrator.
        }
        let refused = keep_private(folder.path());
        assert!(matches!(refused, Err(PrivateFolderError::NotOurs { .. })), "{refused:?}");
    }

    #[test]
    fn programs_belong_to_administrators_afterwards() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("program.exe");
        fs::write(&program, "MZ").unwrap();
        let is_theirs = |path: &Path| {
            let name = wide(path);
            is_owned_by_administrators(PCWSTR(name.as_ptr())).unwrap()
        };
        let was_theirs = is_theirs(&program);
        match keep_programs(folder.path()) {
            Ok(()) => {
                assert!(is_theirs(folder.path()) && is_theirs(&program));
                assert_eq!(fs::read(&program).unwrap(), b"MZ");
            }
            // Only administrators may give something to them.
            Err(error) => assert!(!was_theirs, "{error}"),
        }
    }

    #[test]
    fn windows_folders_belong_to_neither_or_to_administrators() {
        let system = wide(program_data().unwrap());
        assert!(is_owned_by_administrators(PCWSTR(system.as_ptr())).is_ok());
    }
}
