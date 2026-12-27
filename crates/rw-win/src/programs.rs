//! What Windows knows about installed programs: shortcuts, and the list under
//! "Installed apps" with its button for removing them.

use std::path::{Path, PathBuf};

use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR},
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile},
            Registry::{
                HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
                REG_VALUE_TYPE, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW,
                RegGetValueW, RegSetValueExW,
            },
        },
        UI::Shell::{IShellLinkW, ShellLink},
    },
    core::{Interface, PCWSTR},
};

use crate::{Doing, WinError, dialogs::Com, wide};

/// Where Windows looks for this user's programs.
pub const INSTALLED: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

/// One program in the list of installed apps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub website: String,
    pub folder: PathBuf,
    /// The program whose icon stands beside the name.
    pub icon: PathBuf,
    /// Removes the program after asking.
    pub remove: String,
    /// Removes it without asking.
    pub remove_quietly: String,
    pub size_kb: u32,
}

/// Adds the program to the list, or updates it. `list` is usually [`INSTALLED`].
pub fn register(list: &str, id: &str, entry: &Entry) -> Result<(), WinError> {
    let key = Key::create(&format!(r"{list}\{id}"))?;
    for (name, value) in [
        ("DisplayName", entry.name.as_str()),
        ("DisplayVersion", &entry.version),
        ("Publisher", &entry.publisher),
        ("URLInfoAbout", &entry.website),
        ("InstallLocation", &entry.folder.to_string_lossy()),
        ("DisplayIcon", &entry.icon.to_string_lossy()),
        ("UninstallString", &entry.remove),
        ("QuietUninstallString", &entry.remove_quietly),
    ] {
        key.set_text(name, value)?;
    }
    for (name, value) in [("EstimatedSize", entry.size_kb), ("NoModify", 1), ("NoRepair", 1)] {
        key.set_number(name, value)?;
    }
    Ok(())
}

/// The version and folder of a program in the list, if it is there.
pub fn registered(list: &str, id: &str) -> Result<Option<(String, PathBuf)>, WinError> {
    let path = format!(r"{list}\{id}");
    let version = text(&path, "DisplayVersion")?;
    let folder = text(&path, "InstallLocation")?;
    Ok(version.zip(folder.map(PathBuf::from)))
}

/// Takes the program off the list. One that isn't there is no mistake.
pub fn unregister(list: &str, id: &str) -> Result<(), WinError> {
    let path = wide(format!(r"{list}\{id}"));
    // SAFETY: the path ends in a zero.
    match unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(path.as_ptr())) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        result => result.ok().doing("taking a program off the list of installed apps"),
    }
}

/// Makes a shortcut, or replaces it.
pub fn shortcut(
    at: &Path,
    program: &Path,
    arguments: &str,
    description: &str,
) -> Result<(), WinError> {
    let _com = Com::start()?;
    let (at, program) = (wide(at), wide(program));
    let (arguments, description) = (wide(arguments), wide(description));
    let make = || -> windows::core::Result<()> {
        // SAFETY: COM is running on this thread, and every text ends in a zero and
        // outlives the calls.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(PCWSTR(program.as_ptr()))?;
            link.SetArguments(PCWSTR(arguments.as_ptr()))?;
            link.SetDescription(PCWSTR(description.as_ptr()))?;
            link.cast::<IPersistFile>()?.Save(PCWSTR(at.as_ptr()), true)
        }
    };
    make().doing("making a shortcut")
}

/// An open registry key.
struct Key(HKEY);

impl Key {
    fn create(path: &str) -> Result<Self, WinError> {
        let path = wide(path);
        let mut key = HKEY::default();
        // SAFETY: the path ends in a zero, and `key` is writable.
        unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(path.as_ptr()),
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut key,
                None,
            )
        }
        .ok()
        .doing("opening the list of installed apps")?;
        Ok(Self(key))
    }

    fn set_text(&self, name: &str, value: &str) -> Result<(), WinError> {
        let bytes: Vec<u8> = wide(value).into_iter().flat_map(u16::to_le_bytes).collect();
        self.set(name, REG_SZ, &bytes)
    }

    fn set_number(&self, name: &str, value: u32) -> Result<(), WinError> {
        self.set(name, REG_DWORD, &value.to_le_bytes())
    }

    fn set(&self, name: &str, kind: REG_VALUE_TYPE, bytes: &[u8]) -> Result<(), WinError> {
        let name = wide(name);
        // SAFETY: the key is open, and the name ends in a zero.
        unsafe { RegSetValueExW(self.0, PCWSTR(name.as_ptr()), None, kind, Some(bytes)) }
            .ok()
            .doing("writing to the list of installed apps")
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key is ours and open.
        unsafe { _ = RegCloseKey(self.0) };
    }
}

/// A text value of this user's registry, or `None` if there is no such value.
fn text(path: &str, name: &str) -> Result<Option<String>, WinError> {
    let (path, name) = (wide(path), wide(name));
    let mut buffer = vec![0u16; 1024];
    let mut bytes = (buffer.len() * 2) as u32;
    // SAFETY: both texts end in a zero, and `bytes` says how long the buffer is.
    let result: WIN32_ERROR = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(path.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if result == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    result.ok().doing("reading the list of installed apps")?;
    // The length includes the zero at the end.
    let length = (bytes as usize / 2).saturating_sub(1);
    Ok(Some(String::from_utf16_lossy(&buffer[..length])))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A place in the registry that Windows doesn't look at.
    struct TestList(String);

    impl Drop for TestList {
        fn drop(&mut self) {
            let _ = unregister(&self.0, "");
        }
    }

    #[test]
    fn a_program_can_be_listed_updated_and_taken_off() {
        let list = TestList(format!(r"Software\Roomwright tests {}", std::process::id()));
        assert_eq!(registered(&list.0, "Thing").unwrap(), None);
        let mut entry = Entry {
            name: "Thing".into(),
            version: "1.0.0".into(),
            publisher: "Nobody".into(),
            website: "https://example.org/".into(),
            folder: r"C:\Programs\Thïng".into(),
            icon: r"C:\Programs\Thïng\thing.exe".into(),
            remove: r#""C:\Programs\Thïng\remove.exe""#.into(),
            remove_quietly: r#""C:\Programs\Thïng\remove.exe" --silent"#.into(),
            size_kb: 1200,
        };
        for version in ["1.0.0", "1.1.0"] {
            entry.version = version.into();
            register(&list.0, "Thing", &entry).unwrap();
            let found = registered(&list.0, "Thing").unwrap();
            assert_eq!(found, Some((version.into(), entry.folder.clone())));
        }
        unregister(&list.0, "Thing").unwrap();
        assert_eq!(registered(&list.0, "Thing").unwrap(), None);
        unregister(&list.0, "Thing").unwrap();
    }

    #[test]
    fn shortcuts_are_made_and_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let at = folder.path().join("Thïng.lnk");
        let program = std::env::current_exe().unwrap();
        for arguments in ["", "--practice"] {
            shortcut(&at, &program, arguments, "Does things").unwrap();
            let made = std::fs::read(&at).unwrap();
            // What every shortcut file starts with.
            assert_eq!(made[..4], [0x4c, 0, 0, 0], "{arguments}");
        }
    }
}
