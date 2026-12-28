//! Puts the teacher console on a PC for one Windows account, and takes it away
//! again. Neither needs an administrator.

use std::{
    fs::{self, OpenOptions},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

use rw_win::{
    WinError, folders,
    programs::{self, Entry},
};

/// What the list of installed apps calls the entry.
const ID: &str = "Roomwright";
pub const CONSOLE: &str = "roomwright-console.exe";
pub const UNINSTALLER: &str = "roomwright-uninstall.exe";
/// Everything that belongs in the folder. The uninstaller removes only these.
pub const FILES: [&str; 3] = [CONSOLE, UNINSTALLER, "LICENSE.txt"];
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const WEBSITE: &str = "https://roomwright.arunsanjeev.dev/";
/// What Windows reports when another program has a file open.
const SHARING_VIOLATION: i32 = 32;

#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error("Roomwright is open. Close all of its windows, then try again")]
    InUse,
    #[error("this copy of the installer is damaged. Download it again")]
    Damaged,
    #[error("{}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
    #[error(transparent)]
    Windows(#[from] WinError),
}

impl SetupError {
    fn file(path: &Path) -> impl FnOnce(io::Error) -> Self {
        |source| match source.raw_os_error() {
            Some(SHARING_VIOLATION) => Self::InUse,
            _ => Self::File { path: path.into(), source },
        }
    }
}

/// A program inside the installer.
pub struct Packed {
    pub name: &'static str,
    pub length: usize,
    pub bytes: &'static [u8],
}

impl Packed {
    /// Unpacks it. A checksum inside shows whether the installer is whole.
    pub fn unpack(&self) -> Result<Vec<u8>, SetupError> {
        miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(self.bytes, self.length)
            .ok()
            .filter(|bytes| bytes.len() == self.length)
            .ok_or(SetupError::Damaged)
    }
}

/// Where everything goes.
#[derive(Clone, Debug)]
pub struct Places {
    pub folder: PathBuf,
    pub start_menu: PathBuf,
    pub desktop: PathBuf,
    /// The part of the registry that lists installed apps.
    pub list: String,
}

impl Places {
    pub fn usual() -> Result<Self, SetupError> {
        Ok(Self {
            folder: folders::programs()?.join("Roomwright"),
            start_menu: folders::start_menu()?,
            desktop: folders::desktop()?,
            list: programs::INSTALLED.into(),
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

/// Installs or updates. `files` are names from [`FILES`] with their contents.
pub fn install(
    places: &Places,
    files: &[(&str, Vec<u8>)],
    on_desktop: bool,
) -> Result<(), SetupError> {
    let folder = &places.folder;
    fs::create_dir_all(folder).map_err(SetupError::file(folder))?;
    // Checking all of them first means that an update happens completely or not
    // at all.
    for (name, _) in files {
        check_unused(&folder.join(name))?;
    }
    let new = |name: &str| folder.join(format!("{name}.new"));
    for (name, bytes) in files {
        let path = new(name);
        fs::write(&path, bytes).map_err(SetupError::file(&path))?;
    }
    for (name, _) in files {
        let path = folder.join(name);
        fs::rename(new(name), &path).map_err(SetupError::file(&path))?;
    }

    let console = folder.join(CONSOLE);
    let [start, practice, desktop] = places.shortcuts();
    let about = "See and help the student PCs in your room";
    programs::shortcut(&start, &console, "", about)?;
    let about = "Try the console with made-up students";
    programs::shortcut(&practice, &console, "--practice", about)?;
    if on_desktop {
        programs::shortcut(&desktop, &console, "", "See and help the student PCs in your room")?;
    }

    let uninstaller = folder.join(UNINSTALLER);
    let size: usize = files.iter().map(|(_, bytes)| bytes.len()).sum();
    let entry = Entry {
        name: "Roomwright teacher console".into(),
        version: VERSION.into(),
        publisher: "The Roomwright project".into(),
        website: WEBSITE.into(),
        folder: folder.clone(),
        icon: console,
        remove: format!("\"{}\"", uninstaller.display()),
        remove_quietly: format!("\"{}\" --silent", uninstaller.display()),
        size_kb: (size / 1024) as u32,
    };
    programs::register(&places.list, ID, &entry)?;
    Ok(())
}

/// Removes the programs and shortcuts. The teacher's own data stays.
pub fn uninstall(places: &Places) -> Result<(), SetupError> {
    let folder = &places.folder;
    check_unused(&folder.join(CONSOLE))?;
    let files = FILES.map(|name| folder.join(name));
    for path in files.iter().chain(&places.shortcuts()) {
        remove(path)?;
    }
    programs::unregister(&places.list, ID)?;
    // Whatever else someone put there is theirs, and then the folder stays.
    match fs::remove_dir(folder) {
        Err(error)
            if !matches!(error.kind(), ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty) =>
        {
            Err(SetupError::file(folder)(error))
        }
        _ => Ok(()),
    }
}

fn remove(path: &Path) -> Result<(), SetupError> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(SetupError::file(path)(error)),
        _ => Ok(()),
    }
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
    use std::process::{Command, Stdio};

    use tempfile::TempDir;

    use super::*;

    struct Pc {
        root: TempDir,
        places: Places,
    }

    impl Pc {
        fn new() -> Self {
            let root = TempDir::new().unwrap();
            let folder = |name: &str| {
                let path = root.path().join(name);
                fs::create_dir(&path).unwrap();
                path
            };
            let name = root.path().file_name().unwrap().display();
            let places = Places {
                folder: root.path().join("Programs").join("Roomwright"),
                start_menu: folder("Start"),
                desktop: folder("Desktop"),
                // One key, so that nothing is left of it afterwards.
                list: format!(r"Software\Roomwright tests {name}"),
            };
            Self { root, places }
        }

        fn files(&self) -> Vec<String> {
            let mut found = Vec::new();
            let mut folders = vec![self.root.path().to_owned()];
            while let Some(folder) = folders.pop() {
                for entry in fs::read_dir(folder).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        folders.push(path);
                    } else {
                        found.push(path.file_name().unwrap().to_string_lossy().into_owned());
                    }
                }
            }
            found.sort();
            found
        }
    }

    impl Drop for Pc {
        fn drop(&mut self) {
            let _ = programs::unregister(&self.places.list, "");
        }
    }

    fn payload(console: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
        vec![(CONSOLE, console.to_vec()), (UNINSTALLER, b"u".to_vec()), (FILES[2], b"l".to_vec())]
    }

    #[test]
    fn installing_updating_and_removing_leaves_nothing_behind() {
        let pc = Pc::new();
        assert_eq!(pc.places.installed(), None);
        install(&pc.places, &payload(b"old"), false).unwrap();
        assert_eq!(pc.places.installed().as_deref(), Some(VERSION));
        let expected = [
            "LICENSE.txt",
            "Roomwright practice class.lnk",
            "Roomwright.lnk",
            CONSOLE,
            UNINSTALLER,
        ];
        assert_eq!(pc.files(), expected);

        install(&pc.places, &payload(b"new"), true).unwrap();
        assert_eq!(fs::read(pc.places.folder.join(CONSOLE)).unwrap(), b"new");
        assert_eq!(pc.files().len(), expected.len() + 1);

        uninstall(&pc.places).unwrap();
        assert!(pc.files().is_empty(), "{:?}", pc.files());
        assert!(!pc.places.folder.exists());
        assert_eq!(pc.places.installed(), None);
        // Removing it twice is no mistake either.
        uninstall(&pc.places).unwrap();
    }

    #[test]
    fn files_of_other_people_stay() {
        let pc = Pc::new();
        install(&pc.places, &payload(b"c"), false).unwrap();
        fs::write(pc.places.folder.join("notes.txt"), "mine").unwrap();
        uninstall(&pc.places).unwrap();
        assert_eq!(pc.files(), ["notes.txt"]);
    }

    #[test]
    fn nothing_changes_while_the_console_is_open() {
        let pc = Pc::new();
        // Any program that waits will do.
        let waiting =
            Path::new(&std::env::var_os("SystemRoot").unwrap()).join(r"System32\more.com");
        install(&pc.places, &payload(&fs::read(waiting).unwrap()), false).unwrap();
        let mut running = Command::new(pc.places.folder.join(CONSOLE))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();

        let before = pc.files();
        let updated = install(&pc.places, &payload(b"new"), true);
        let removed = uninstall(&pc.places);
        let after = pc.files();
        running.kill().unwrap();
        running.wait().unwrap();
        assert!(matches!(updated, Err(SetupError::InUse)), "{updated:?}");
        assert!(matches!(removed, Err(SetupError::InUse)), "{removed:?}");
        assert_eq!(before, after);
    }

    #[test]
    fn a_damaged_installer_is_noticed() {
        let whole = miniz_oxide::deflate::compress_to_vec_zlib(b"a program", 9);
        let packed = |bytes: Vec<u8>, length| Packed { name: "x", length, bytes: bytes.leak() };
        assert_eq!(packed(whole.clone(), 9).unpack().unwrap(), b"a program");
        assert!(packed(whole.clone(), 8).unpack().is_err());
        assert!(packed(whole.clone(), 10).unpack().is_err());
        let mut damaged = whole;
        *damaged.last_mut().unwrap() ^= 1;
        assert!(packed(damaged, 9).unpack().is_err());
    }
}
