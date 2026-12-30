//! What Windows knows about installed programs: shortcuts, and the list under
//! "Installed apps" with its button for removing them.

use std::path::{Path, PathBuf};

use windows::{
    Win32::{
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile},
        UI::Shell::{IShellLinkW, ShellLink},
    },
    core::{Interface, PCWSTR},
};

use crate::{
    Doing, WinError,
    dialogs::Com,
    registry::{Key, Root, Value, delete_tree},
    wide,
};

/// Where Windows keeps a list of installed apps.
const INSTALLED: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

/// A list of installed apps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    root: Root,
    path: String,
}

impl List {
    /// Programs that only this user has.
    pub fn of_this_user() -> Self {
        Self { root: Root::ThisUser, path: INSTALLED.into() }
    }

    /// Programs for everybody who uses this PC. Only administrators can change it.
    pub fn of_this_pc() -> Self {
        Self { root: Root::Machine, path: INSTALLED.into() }
    }

    /// Any other key of this user, for tests.
    pub fn at(path: impl Into<String>) -> Self {
        Self { root: Root::ThisUser, path: path.into() }
    }

    fn key(&self, id: &str) -> String {
        format!(r"{}\{id}", self.path)
    }
}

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

/// Adds the program to the list, or updates it.
pub fn register(list: &List, id: &str, entry: &Entry) -> Result<(), WinError> {
    let key = Key::create(list.root, &list.key(id))?;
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
        key.set(name, &Value::from(value))?;
    }
    for (name, value) in [("EstimatedSize", entry.size_kb), ("NoModify", 1), ("NoRepair", 1)] {
        key.set(name, &Value::from(value))?;
    }
    Ok(())
}

/// The version and folder of a program in the list, if it is there.
pub fn registered(list: &List, id: &str) -> Result<Option<(String, PathBuf)>, WinError> {
    let Some(key) = Key::open(list.root, &list.key(id))? else {
        return Ok(None);
    };
    let text = |name| match key.get(name)? {
        Some(Value::Text(text)) => Ok(Some(text)),
        _ => Ok::<_, WinError>(None),
    };
    let (version, folder) = (text("DisplayVersion")?, text("InstallLocation")?);
    Ok(version.zip(folder.map(PathBuf::from)))
}

/// Takes the program off the list. One that isn't there is no mistake.
pub fn unregister(list: &List, id: &str) -> Result<(), WinError> {
    delete_tree(list.root, &list.key(id))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::tests::TestKey;

    #[test]
    fn a_program_can_be_listed_updated_and_taken_off() {
        let own = TestKey::new("programs");
        let list = List::at(&own.0);
        assert_eq!(registered(&list, "Thing").unwrap(), None);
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
            register(&list, "Thing", &entry).unwrap();
            let found = registered(&list, "Thing").unwrap();
            assert_eq!(found, Some((version.into(), entry.folder.clone())));
        }
        unregister(&list, "Thing").unwrap();
        assert_eq!(registered(&list, "Thing").unwrap(), None);
        unregister(&list, "Thing").unwrap();
    }

    /// Everybody may look at the list of the PC.
    #[test]
    fn the_lists_of_installed_apps_can_be_read() {
        for list in [List::of_this_user(), List::of_this_pc()] {
            assert_eq!(registered(&list, "Roomwright has no such entry").unwrap(), None);
        }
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
