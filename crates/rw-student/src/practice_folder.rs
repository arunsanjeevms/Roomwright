//! A folder for something made up, such as the files of a practice PC. It goes away with
//! its owner, and if that is stopped the hard way, the next one clears up.

use std::{
    env,
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process,
    sync::{
        Once,
        atomic::{AtomicU32, Ordering},
    },
    thread,
    time::Duration,
};

const ALL: &str = "Roomwright practice";
/// Windows deletes the file when its last user is gone, however that ended.
const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;

pub struct PracticeFolder {
    path: PathBuf,
    /// Is there as long as the folder is in use.
    mark: Option<File>,
}

impl PracticeFolder {
    /// Only gives it a place. The folder is made with whatever comes into it first.
    #[expect(clippy::new_without_default, reason = "it clears away and marks something")]
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        static FIRST: Once = Once::new();
        let all = env::temp_dir().join(ALL);
        FIRST.call_once(|| clear_away(&all));
        let path = all.join(format!("{}-{}", process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let mark = mark(&path);
        if let Err(error) = &mark {
            tracing::warn!(%error, "a practice folder can't be marked as used");
        }
        Self { path, mark: mark.ok() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for PracticeFolder {
    fn drop(&mut self) {
        // Somebody may still be writing the last file into it.
        for _ in 0..20 {
            let _ = fs::remove_dir_all(&self.path);
            if !self.path.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        self.mark = None;
        // This works only if it's empty.
        let _ = self.path.parent().map(fs::remove_dir);
    }
}

/// Where the mark of a folder is: next to it.
fn mark_of(folder: &Path) -> PathBuf {
    folder.with_extension("used")
}

fn mark(folder: &Path) -> io::Result<File> {
    let mut last = Ok(());
    // Somebody else may just be clearing the folder around it away.
    for _ in 0..20 {
        last = folder.parent().map_or(Ok(()), fs::create_dir_all);
        let mut options = OpenOptions::new();
        options.write(true).create(true).custom_flags(FILE_FLAG_DELETE_ON_CLOSE);
        match options.open(mark_of(folder)) {
            Ok(file) => return Ok(file),
            Err(error) => last = last.and(Err(error)),
        }
    }
    last.and(Err(io::ErrorKind::NotFound.into()))
}

/// Clears away what a program left behind that was stopped the hard way.
fn clear_away(all: &Path) {
    for entry in fs::read_dir(all).into_iter().flatten().flatten() {
        let folder = entry.path();
        if folder.is_dir() && !mark_of(&folder).exists() {
            let _ = fs::remove_dir_all(folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_with_its_owner_also_while_somebody_writes() {
        let folder = PracticeFolder::new();
        let (path, mark) = (folder.path().to_owned(), mark_of(folder.path()));
        let inside = path.join("07");
        fs::create_dir_all(&inside).unwrap();
        let busy = File::create(inside.join("equipment.toml")).unwrap();
        assert!(mark.exists());
        let writer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            drop(busy);
            let _ = fs::write(inside.join("actions.toml"), "late");
        });
        drop(folder);
        writer.join().unwrap();
        assert!(!path.exists() && !mark.exists());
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
