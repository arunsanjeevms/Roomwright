//! The files of a made-up student PC. They are real files, but in a folder of their
//! own, so nothing here can reach the files of whoever sits at this PC.

use std::{
    env,
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process,
    sync::{
        Mutex, MutexGuard, Once, PoisonError,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
};

use rw_proto::files::{Folder, Location, safe_name};

use crate::Disk;

const HOME: &str = "Roomwright practice";
const RECYCLE_BIN: &str = "Recycle Bin";
/// Windows deletes the file when its last user is gone, however that ended.
const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;

pub struct SimulatedDisk {
    home: PathBuf,
    /// Is there as long as the folder is in use.
    mark: Option<File>,
    room: AtomicU64,
    has_bin: AtomicBool,
    opened: Mutex<Vec<PathBuf>>,
    pub(crate) trouble: Mutex<Option<String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where the mark of a folder is: next to it.
fn mark_of(home: &Path) -> PathBuf {
    home.with_extension("used")
}

fn mark(home: &Path) -> io::Result<File> {
    let mut last = Ok(());
    // Somebody else may just be clearing the folder around it away.
    for _ in 0..20 {
        last = home.parent().map_or(Ok(()), fs::create_dir_all);
        let mut options = OpenOptions::new();
        options.write(true).create(true).custom_flags(FILE_FLAG_DELETE_ON_CLOSE);
        match options.open(mark_of(home)) {
            Ok(file) => return Ok(file),
            Err(error) => last = last.and(Err(error)),
        }
    }
    last.and(Err(io::ErrorKind::NotFound.into()))
}

/// Clears away what a program left behind that was stopped the hard way.
fn clear_away(all: &Path) {
    for entry in fs::read_dir(all).into_iter().flatten().flatten() {
        let home = entry.path();
        if home.is_dir() && !mark_of(&home).exists() {
            let _ = fs::remove_dir_all(home);
        }
    }
}

impl Default for SimulatedDisk {
    fn default() -> Self {
        Self::new()
    }
}

impl SimulatedDisk {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        static FIRST: Once = Once::new();
        let all = env::temp_dir().join(HOME);
        FIRST.call_once(|| clear_away(&all));
        let home = all.join(format!("{}-{}", process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let mark = mark(&home);
        if let Err(error) = &mark {
            tracing::warn!(%error, "a practice folder can't be marked as used");
        }
        Self {
            home,
            mark: mark.ok(),
            room: AtomicU64::new(80 << 30),
            has_bin: AtomicBool::new(true),
            opened: Mutex::default(),
            trouble: Mutex::default(),
        }
    }

    /// The folder that has all the others in it.
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// Where a folder of the student really is. It is there from now on.
    pub fn path(&self, at: &Location) -> PathBuf {
        let mut path = self.home.clone();
        match &at.folder {
            // Never the folder that this really is on this PC.
            Folder::Other(other) => {
                path.push("Drives");
                path.extend(
                    other.split(['\\', '/']).filter(|part| !part.is_empty()).map(safe_name),
                );
            }
            folder => {
                path.push(Location { folder: folder.clone(), below: String::new() }.to_string())
            }
        }
        if !at.below.is_empty() {
            path.push(&at.below);
        }
        if fs::create_dir_all(&path).is_err() {
            tracing::warn!("a practice folder can't be made");
        }
        path
    }

    /// Lets the student have a file.
    pub fn put(
        &self,
        at: &Location,
        name: &str,
        contents: impl AsRef<[u8]>,
    ) -> io::Result<PathBuf> {
        let path = self.path(at).join(name);
        fs::write(&path, contents)?;
        Ok(path)
    }

    /// The names of the files in one folder, in order.
    pub fn list(&self, at: &Location) -> Vec<String> {
        names_in(&self.path(at))
    }

    pub fn recycled(&self) -> Vec<String> {
        names_in(&self.home.join(RECYCLE_BIN))
    }

    pub fn opened(&self) -> Vec<PathBuf> {
        lock(&self.opened).clone()
    }

    pub fn set_room(&self, bytes: u64) {
        self.room.store(bytes, Ordering::Relaxed);
    }

    /// Makes this like a network drive, where nothing can be recycled.
    pub fn take_bin_away(&self) {
        self.has_bin.store(false, Ordering::Relaxed);
    }

    fn check(&self) -> Result<(), String> {
        lock(&self.trouble).clone().map_or(Ok(()), Err)
    }
}

fn names_in(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names: Vec<_> =
        entries.map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

impl Disk for SimulatedDisk {
    fn folder(&self, folder: &Folder) -> Result<PathBuf, String> {
        self.check()?;
        Ok(self.path(&Location { folder: folder.clone(), below: String::new() }))
    }

    fn incoming(&self) -> Result<PathBuf, String> {
        Ok(self.home.join("Incoming"))
    }

    fn room(&self, _folder: &Path) -> Result<u64, String> {
        Ok(self.room.load(Ordering::Relaxed))
    }

    fn settle_in(&self, _file: &Path) {}

    fn recycle(&self, files: &[PathBuf]) -> Vec<Result<(), String>> {
        let bin = self.home.join(RECYCLE_BIN);
        let recycle = |file: &PathBuf| {
            if !self.has_bin.load(Ordering::Relaxed) {
                return Err("there is no Recycle Bin on this drive".to_owned());
            }
            let failed = |error: io::Error| error.to_string();
            fs::create_dir_all(&bin).map_err(failed)?;
            fs::rename(file, bin.join(file.file_name().unwrap_or_default())).map_err(failed)
        };
        files.iter().map(recycle).collect()
    }

    fn open(&self, what: &Path) -> Result<(), String> {
        self.check()?;
        lock(&self.opened).push(what.to_owned());
        Ok(())
    }
}

impl Drop for SimulatedDisk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
        self.mark = None;
        // This works only if it's empty.
        let _ = self.home.parent().map(fs::remove_dir);
    }
}

#[cfg(test)]
mod tests {
    use rw_proto::files::Folder;

    use super::*;

    fn documents() -> Location {
        Location { folder: Folder::Documents, below: String::new() }
    }

    #[test]
    fn nothing_stays_behind() {
        let disk = SimulatedDisk::new();
        let file = disk.put(&documents(), "Plan.txt", "Day 1").unwrap();
        let mark = mark_of(disk.home());
        assert!(file.starts_with(disk.home()) && file.exists() && mark.exists());
        drop(disk);
        assert!(!file.exists() && !mark.exists());
    }

    #[test]
    fn what_a_crash_left_behind_is_cleared_away() {
        let folder = tempfile::tempdir().unwrap();
        let [used, left] = ["1-0", "2-0"].map(|name| folder.path().join(name).join("Documents"));
        for documents in [&used, &left] {
            fs::create_dir_all(documents).unwrap();
            fs::write(documents.join("Plan.txt"), "Day 1").unwrap();
        }
        let mark = mark(used.parent().unwrap()).unwrap();
        clear_away(folder.path());
        assert!(used.join("Plan.txt").exists());
        assert!(!left.parent().unwrap().exists());
        // The program with the other folder ends.
        drop(mark);
        clear_away(folder.path());
        assert!(!used.exists());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
    }
}
