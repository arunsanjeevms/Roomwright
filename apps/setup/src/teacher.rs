//! The teacher console, for one Windows account and without an administrator.

use std::{
    fs::OpenOptions,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use rw_win::{
    folders,
    programs::{self, Entry, List},
};

use crate::{
    CONSOLE, GUIDE, LICENCE, PUBLISHER, SetupError, UNINSTALLER, VERSION, WEBSITE,
    files::{Files, Swap, clear_up, remove, remove_if_empty},
};

/// What the list of installed apps calls the entry.
const ID: &str = "Roomwright";
/// Everything that belongs in the folder. The uninstaller removes only these.
pub const FILES: [&str; 4] = [CONSOLE, UNINSTALLER, LICENCE, GUIDE];

/// Where everything goes.
#[derive(Clone, Debug)]
pub struct Places {
    pub folder: PathBuf,
    pub start_menu: PathBuf,
    pub desktop: PathBuf,
    pub list: List,
}

impl Places {
    pub fn usual() -> Result<Self, SetupError> {
        Ok(Self {
            folder: folders::programs()?.join("Roomwright"),
            start_menu: folders::start_menu()?,
            desktop: folders::desktop()?,
            list: List::of_this_user(),
        })
    }

    fn shortcuts(&self) -> [PathBuf; 3] {
        [
            self.start_menu.join("Roomwright.lnk"),
            self.start_menu.join("Roomwright practice class.lnk"),
            self.desktop.join("Roomwright.lnk"),
        ]
    }

    /// The version that is installed already, if any.
    pub fn installed(&self) -> Option<String> {
        let (version, folder) = programs::registered(&self.list, ID).ok()??;
        folder.join(CONSOLE).is_file().then_some(version)
    }
}

/// Installs or updates. `files` are those of [`FILES`].
pub fn install(places: &Places, files: &Files, on_desktop: bool) -> Result<(), SetupError> {
    let folder = &places.folder;
    // The teacher would go on with the old version and wonder.
    check_unused(&folder.join(CONSOLE))?;
    let swap = Swap::make(folder, files)?;
    match register(places, files, on_desktop) {
        Ok(()) => swap.keep(),
        Err(error) => {
            swap.undo();
            return Err(error);
        }
    }
    Ok(())
}

fn register(places: &Places, files: &Files, on_desktop: bool) -> Result<(), SetupError> {
    let console = places.folder.join(CONSOLE);
    let [start, practice, desktop] = places.shortcuts();
    let about = "See and help the student PCs in your room";
    programs::shortcut(&start, &console, "", about)?;
    if on_desktop {
        programs::shortcut(&desktop, &console, "", about)?;
    }
    let about = "Try the console with made-up students";
    programs::shortcut(&practice, &console, "--practice", about)?;

    let uninstaller = places.folder.join(UNINSTALLER);
    let size: usize = files.iter().map(|(_, bytes)| bytes.len()).sum();
    let entry = Entry {
        name: "Roomwright teacher console".into(),
        version: VERSION.into(),
        publisher: PUBLISHER.into(),
        website: WEBSITE.into(),
        folder: places.folder.clone(),
        icon: console,
        remove: format!("\"{}\"", uninstaller.display()),
        remove_quietly: format!("\"{}\" --silent", uninstaller.display()),
        size_kb: (size / 1024) as u32,
    };
    Ok(programs::register(&places.list, ID, &entry)?)
}

/// Removes the programs and shortcuts. The teacher's own data stays.
pub fn uninstall(places: &Places) -> Result<(), SetupError> {
    let folder = &places.folder;
    check_unused(&folder.join(CONSOLE))?;
    let files = FILES.map(|name| folder.join(name));
    for path in files.iter().chain(&places.shortcuts()) {
        remove(path)?;
    }
    clear_up(folder);
    programs::unregister(&places.list, ID)?;
    // Whatever else someone put there is theirs, and then the folder stays.
    remove_if_empty(folder)
}

/// Windows doesn't let anyone write to a program that is running.
fn check_unused(path: &Path) -> Result<(), SetupError> {
    match OpenOptions::new().write(true).open(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(SetupError::file(path)(error)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        process::{Command, Stdio},
    };

    use super::*;
    use crate::testing::Pc;

    fn payload(console: &[u8]) -> Files {
        let others = [UNINSTALLER, LICENCE, GUIDE].map(|name| (name, name.into()));
        [(CONSOLE, console.to_vec())].into_iter().chain(others).collect()
    }

    #[test]
    fn installing_updating_and_removing_leaves_nothing_behind() {
        let pc = Pc::new();
        assert_eq!(pc.teacher.installed(), None);
        install(&pc.teacher, &payload(b"old"), false).unwrap();
        assert_eq!(pc.teacher.installed().as_deref(), Some(VERSION));
        let expected = [
            "LICENSE.txt",
            "Roomwright practice class.lnk",
            "Roomwright.lnk",
            GUIDE,
            CONSOLE,
            UNINSTALLER,
        ];
        assert_eq!(pc.files(), expected);

        install(&pc.teacher, &payload(b"new"), true).unwrap();
        assert_eq!(fs::read(pc.teacher.folder.join(CONSOLE)).unwrap(), b"new");
        assert_eq!(pc.files().len(), expected.len() + 1);

        uninstall(&pc.teacher).unwrap();
        assert!(pc.files().is_empty(), "{:?}", pc.files());
        assert!(!pc.teacher.folder.exists());
        assert_eq!(pc.teacher.installed(), None);
        // Removing it twice is no mistake either.
        uninstall(&pc.teacher).unwrap();
    }

    #[test]
    fn files_of_other_people_stay() {
        let pc = Pc::new();
        install(&pc.teacher, &payload(b"c"), false).unwrap();
        fs::write(pc.teacher.folder.join("notes.txt"), "mine").unwrap();
        uninstall(&pc.teacher).unwrap();
        assert_eq!(pc.files(), ["notes.txt"]);
    }

    #[test]
    fn nothing_changes_while_the_console_is_open() {
        let pc = Pc::new();
        install(&pc.teacher, &payload(&crate::testing::program_that_waits()), false).unwrap();
        let mut running = Command::new(pc.teacher.folder.join(CONSOLE))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();

        let before = pc.files();
        let updated = install(&pc.teacher, &payload(b"new"), true);
        let removed = uninstall(&pc.teacher);
        let after = pc.files();
        running.kill().unwrap();
        running.wait().unwrap();
        assert!(matches!(updated, Err(SetupError::InUse)), "{updated:?}");
        assert!(matches!(removed, Err(SetupError::InUse)), "{removed:?}");
        assert_eq!(before, after);
    }
}
