//! The files of a made-up student PC. They are real files, but in a folder of their
//! own, so nothing here can reach the files of whoever sits at this PC.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use rw_proto::files::{Folder, Location, safe_name};

use crate::{Disk, PracticeFolder};

const RECYCLE_BIN: &str = "Recycle Bin";

pub struct SimulatedDisk {
    home: PracticeFolder,
    room: AtomicU64,
    has_bin: AtomicBool,
    opened: Mutex<Vec<PathBuf>>,
    pub(crate) trouble: Mutex<Option<String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Default for SimulatedDisk {
    fn default() -> Self {
        Self::new()
    }
}

impl SimulatedDisk {
    pub fn new() -> Self {
        Self {
            home: PracticeFolder::new(),
            room: AtomicU64::new(80 << 30),
            has_bin: AtomicBool::new(true),
            opened: Mutex::default(),
            trouble: Mutex::default(),
        }
    }

    /// The folder that has all the others in it.
    pub fn home(&self) -> &Path {
        self.home.path()
    }

    /// Where a folder of the student really is. It is there from now on.
    pub fn path(&self, at: &Location) -> PathBuf {
        let mut path = self.home().to_owned();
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
        names_in(&self.home().join(RECYCLE_BIN))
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
        Ok(self.home().join("Incoming"))
    }

    fn room(&self, _folder: &Path) -> Result<u64, String> {
        Ok(self.room.load(Ordering::Relaxed))
    }

    fn settle_in(&self, _file: &Path) {}

    fn recycle(&self, files: &[PathBuf]) -> Vec<Result<(), String>> {
        let bin = self.home().join(RECYCLE_BIN);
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
        assert!(file.starts_with(disk.home()) && file.exists());
        drop(disk);
        assert!(!file.exists());
    }
}
