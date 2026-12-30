//! Puts programs into a folder so that either all of them change or none does, also
//! while the old ones are running.

use std::{
    fs, io,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use rw_win::files::delete_at_next_start;

use crate::SetupError;

/// Names of files and what goes into them.
pub type Files = Vec<(&'static str, Vec<u8>)>;

/// What Windows reports when another program has a file open, and when that is a
/// running program.
const SHARING_VIOLATION: i32 = 32;
const ACCESS_DENIED: i32 = 5;
/// A program that was told to end needs a moment, and so does whatever looks for
/// viruses in a new one.
const PATIENCE: Duration =
    if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(8) };
const LOOK_AGAIN: Duration = Duration::from_millis(100);

/// Old files that made way for new ones, until it is clear which of them stay.
#[must_use]
pub struct Swap {
    /// Where the new file is, and where the old one is now if there was one.
    changed: Vec<(PathBuf, Option<PathBuf>)>,
}

impl Swap {
    pub fn make(folder: &Path, files: &Files) -> Result<Self, SetupError> {
        fs::create_dir_all(folder).map_err(SetupError::file(folder))?;
        clear_up(folder);
        // All of them first, because the drive may be full.
        let new = |name: &str| folder.join(format!("{name}.new"));
        for (name, bytes) in files {
            let path = new(name);
            if let Err(error) = fs::write(&path, bytes) {
                clear_up(folder);
                return Err(SetupError::file(&path)(error));
            }
        }
        let mut swap = Self { changed: Vec::new() };
        for (name, _) in files {
            if let Err(error) = swap.replace(&folder.join(name), &new(name)) {
                swap.undo();
                clear_up(folder);
                return Err(error);
            }
        }
        Ok(swap)
    }

    /// A running program can't be written to, but it can be renamed.
    fn replace(&mut self, path: &Path, new: &Path) -> Result<(), SetupError> {
        let aside = aside(path);
        let old = match patiently(|| fs::rename(path, &aside)) {
            Ok(()) => Some(aside),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(SetupError::file(path)(error)),
        };
        self.changed.push((path.to_owned(), old));
        patiently(|| fs::rename(new, path)).map_err(SetupError::file(path))
    }

    /// Whether there were programs before.
    pub fn is_update(&self) -> bool {
        self.changed.iter().any(|(_, old)| old.is_some())
    }

    /// Puts everything back as it was, as far as possible.
    pub fn undo(self) {
        for (path, old) in self.changed.into_iter().rev() {
            match old {
                Some(old) => {
                    // The new one may be running by now.
                    let new = aside(&path);
                    let _ = patiently(|| fs::rename(&path, &new));
                    let _ = patiently(|| fs::rename(&old, &path));
                    remove_or_later(&new);
                }
                None => remove_or_later(&path),
            }
        }
    }

    /// Deletes the old files.
    pub fn keep(self) {
        for old in self.changed.into_iter().filter_map(|(_, old)| old) {
            remove_or_later(&old);
        }
    }
}

/// A name beside the file that nothing else has.
fn aside(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let free = |number: &u32| !path.with_file_name(format!("{name}.{number}.old")).exists();
    let number = (0..1000).find(free).unwrap_or_default();
    path.with_file_name(format!("{name}.{number}.old"))
}

/// Whether the folder has exactly these files already.
pub fn has_all(folder: &Path, files: &Files) -> bool {
    files.iter().all(|(name, bytes)| fs::read(folder.join(name)).is_ok_and(|old| old == *bytes))
}

/// Deletes what an earlier installer didn't finish.
pub fn clear_up(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_ours = crate::ALL_FILES.iter().any(|file| name.starts_with(&format!("{file}.")));
        if is_ours && (name.ends_with(".old") || name.ends_with(".new")) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Tries again for a while if somebody has the file open.
fn patiently(mut action: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        match action() {
            Err(error)
                if matches!(error.raw_os_error(), Some(SHARING_VIOLATION | ACCESS_DENIED))
                    && Instant::now() < deadline =>
            {
                thread::sleep(LOOK_AGAIN);
            }
            result => return result,
        }
    }
}

/// Deletes a file. One that isn't there is no mistake.
pub fn remove(path: &Path) -> Result<(), SetupError> {
    match patiently(|| fs::remove_file(path)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(SetupError::file(path)(error)),
        _ => Ok(()),
    }
}

/// Deletes a file now, or when Windows starts the next time.
pub fn remove_or_later(path: &Path) {
    if remove(path).is_err() {
        // Only an administrator can do that. For others, the next installer clears up.
        let _ = delete_at_next_start(path);
    }
}

/// Deletes the folder unless somebody has put something else there.
pub fn remove_if_empty(folder: &Path) -> Result<(), SetupError> {
    use io::ErrorKind::{DirectoryNotEmpty, NotFound};
    match fs::remove_dir(folder) {
        Err(error) if !matches!(error.kind(), NotFound | DirectoryNotEmpty) => {
            Err(SetupError::file(folder)(error))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::{CONSOLE, LICENCE};

    fn files(console: &[u8]) -> Files {
        vec![(CONSOLE, console.to_vec()), (LICENCE, b"licence".to_vec())]
    }

    fn names(folder: &Path) -> Vec<String> {
        let entries = fs::read_dir(folder).unwrap().map(Result::unwrap);
        let mut names: Vec<_> =
            entries.map(|entry| entry.file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn new_files_can_be_kept_or_taken_back() {
        let root = TempDir::new().unwrap();
        let folder = root.path().join("programs");
        let first = Swap::make(&folder, &files(b"one")).unwrap();
        assert!(!first.is_update());
        first.undo();
        assert!(names(&folder).is_empty());

        Swap::make(&folder, &files(b"one")).unwrap().keep();
        assert!(has_all(&folder, &files(b"one")) && !has_all(&folder, &files(b"two")));
        let second = Swap::make(&folder, &files(b"two")).unwrap();
        assert!(second.is_update() && has_all(&folder, &files(b"two")));
        second.undo();
        assert!(has_all(&folder, &files(b"one")));
        assert_eq!(names(&folder), [LICENCE, CONSOLE]);
        Swap::make(&folder, &files(b"two")).unwrap().keep();
        assert!(has_all(&folder, &files(b"two")));
        assert_eq!(names(&folder), [LICENCE, CONSOLE]);
    }

    #[test]
    fn if_one_file_cant_be_replaced_none_is() {
        let root = TempDir::new().unwrap();
        Swap::make(root.path(), &files(b"one")).unwrap().keep();
        // A folder that somebody is working in can't be moved out of the way.
        let licence = root.path().join(LICENCE);
        fs::remove_file(&licence).unwrap();
        fs::create_dir(&licence).unwrap();
        let _held = hold(&licence);
        assert!(Swap::make(root.path(), &files(b"two")).is_err());
        assert_eq!(fs::read(root.path().join(CONSOLE)).unwrap(), b"one");
        assert_eq!(names(root.path()), [LICENCE, CONSOLE]);
    }

    /// Keeps others from moving a folder, as long as the result is there.
    fn hold(folder: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(folder)
            .unwrap()
    }

    #[test]
    fn leftovers_go_and_other_things_stay() {
        let root = TempDir::new().unwrap();
        for name in ["roomwright-console.exe.0.old", "LICENSE.txt.new", "notes.old", "mine.new"] {
            fs::write(root.path().join(name), "").unwrap();
        }
        clear_up(root.path());
        assert_eq!(names(root.path()), ["mine.new", "notes.old"]);
    }
}
