//! Puts Roomwright on a PC and takes it away again: the console for a teacher, or the
//! program that lets a teacher see and help on a student's PC.

pub mod files;
pub mod student;
pub mod teacher;
pub mod window;

use std::{
    io,
    path::{Path, PathBuf},
};

use rw_link::EnrolmentError;
use rw_win::WinError;

pub const CONSOLE: &str = "roomwright-console.exe";
pub const STUDENT: &str = "roomwright-student.exe";
pub const AGENT: &str = "roomwright-agent.exe";
pub const UNINSTALLER: &str = "roomwright-uninstall.exe";
pub const LICENCE: &str = "LICENSE.txt";
pub const ALL_FILES: [&str; 5] = [CONSOLE, STUDENT, AGENT, UNINSTALLER, LICENCE];
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const WEBSITE: &str = "https://roomwright.arunsanjeev.dev/";
const PUBLISHER: &str = "The Roomwright project";
/// What Windows reports when another program has a file open.
const SHARING_VIOLATION: i32 = 32;

#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error("Roomwright is open. Close all of its windows, then try again")]
    InUse,
    #[error("this copy of the installer is damaged. Download it again")]
    Damaged,
    #[error("a student's PC needs an administrator")]
    NeedsAdministrator,
    #[error(
        "parts of Roomwright are missing here. Run its installer once more, then remove it again"
    )]
    Incomplete,
    #[error("{}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
    #[error(transparent)]
    Enrolment(#[from] EnrolmentError),
    /// What the student program says, as it is.
    #[error("{0}")]
    Student(String),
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

    /// What the installer ends with, for whoever runs it from a script.
    pub fn code(&self) -> u8 {
        match self {
            Self::NeedsAdministrator => NEEDS_ADMINISTRATOR,
            _ => FAILED,
        }
    }
}

pub const FAILED: u8 = 1;
/// An option that isn't known.
pub const MISUSED: u8 = 2;
pub const NEEDS_ADMINISTRATOR: u8 = 3;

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

#[cfg(test)]
mod testing {
    use std::{fs, path::Path};

    use rw_win::programs::{self, List};
    use tempfile::TempDir;

    use crate::{student, teacher};

    /// Folders and a key that stand for a whole PC.
    pub struct Pc {
        root: TempDir,
        pub teacher: teacher::Places,
        pub student: student::Places,
    }

    impl Pc {
        pub fn new() -> Self {
            let root = TempDir::new().unwrap();
            let folder = |name: &str| {
                let path = root.path().join(name);
                fs::create_dir(&path).unwrap();
                path
            };
            let name = root.path().file_name().unwrap().display();
            // One key, so that nothing is left of it afterwards.
            let list = List::at(format!(r"Software\Roomwright tests {name}"));
            let teacher = teacher::Places {
                folder: root.path().join("Programs").join("Roomwright"),
                start_menu: folder("Start"),
                desktop: folder("Desktop"),
                list: list.clone(),
            };
            let folder = root.path().join("Program Files").join("Roomwright");
            Self { root, teacher, student: student::Places { folder, list } }
        }

        pub fn files(&self) -> Vec<String> {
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
            let _ = programs::unregister(&self.teacher.list, "");
        }
    }

    pub fn program_that_waits() -> Vec<u8> {
        let windows = std::env::var_os("SystemRoot").unwrap();
        fs::read(Path::new(&windows).join(r"System32\more.com")).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
