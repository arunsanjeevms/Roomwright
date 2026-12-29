//! Keeps the keys of encrypted recordings, so that they open here without a password.
//!
//! Every new password brings a new key. The older ones stay for the recordings that were
//! made with them. Windows seals the files for this user.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use rw_record::RecordingKey;
use rw_win::secrets::{Scope, SecretFile, SecretFileError};

const ENDING: &str = "rwkey";

pub struct KeyChain {
    folder: PathBuf,
}

/// What there was at the start.
#[derive(Default)]
pub struct Kept {
    /// For new recordings.
    pub current: Option<RecordingKey>,
    pub older: Vec<RecordingKey>,
    /// There are some that Windows doesn't open any more.
    pub is_damaged: bool,
}

impl KeyChain {
    pub fn new(console_folder: &Path) -> Self {
        Self { folder: console_folder.join("recording-keys") }
    }

    /// The numbers of all keys, the newest first.
    fn numbers(&self) -> io::Result<Vec<u32>> {
        let files = match fs::read_dir(&self.folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            files => files?,
        };
        let number = |file: io::Result<fs::DirEntry>| {
            let path = file.ok()?.path();
            path.extension().filter(|ending| *ending == ENDING)?;
            path.file_stem()?.to_str()?.parse::<u32>().ok()
        };
        let mut numbers: Vec<u32> = files.filter_map(number).collect();
        numbers.sort_unstable_by(|a, b| b.cmp(a));
        Ok(numbers)
    }

    fn file(&self, number: u32) -> SecretFile {
        let path = self.folder.join(format!("{number}.{ENDING}"));
        SecretFile::new(path, "recording key", Scope::User)
    }

    pub fn load(&self) -> io::Result<Kept> {
        let mut kept = Kept::default();
        for (place, number) in self.numbers()?.into_iter().enumerate() {
            let bytes = self.file(number).load().unwrap_or_else(|error| {
                tracing::error!(%error, "a key for recordings can't be read");
                None
            });
            match bytes.and_then(|bytes| RecordingKey::from_bytes(&bytes)) {
                // An older one never takes its place, or a password that was given up
                // would open new recordings.
                Some(key) if place == 0 => kept.current = Some(key),
                Some(key) => kept.older.push(key),
                None => kept.is_damaged = true,
            }
        }
        Ok(kept)
    }

    /// From now on, this is the key for new recordings.
    pub fn keep(&self, key: &RecordingKey) -> Result<(), SecretFileError> {
        let failed = |source| SecretFileError::File { path: self.folder.clone(), source };
        let next = self.numbers().map_err(failed)?.first().map_or(1, |last| last + 1);
        self.file(next).create(&key.to_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_key_is_for_new_recordings() {
        let folder = tempfile::tempdir().unwrap();
        let chain = KeyChain::new(folder.path());
        let kept = chain.load().unwrap();
        assert!(kept.current.is_none() && kept.older.is_empty() && !kept.is_damaged);
        let keys = ["blue whale 7", "green turtle 8", "red squirrel 9"]
            .map(|password| RecordingKey::new(password).unwrap());
        for key in &keys {
            chain.keep(key).unwrap();
        }
        let same = |a: &RecordingKey, b: &RecordingKey| *a.to_bytes() == *b.to_bytes();
        let kept = chain.load().unwrap();
        assert!(same(kept.current.as_ref().unwrap(), &keys[2]));
        assert!(same(&kept.older[0], &keys[1]) && same(&kept.older[1], &keys[0]));
        // Nobody can read them in the files.
        let file = fs::read(folder.path().join("recording-keys").join("3.rwkey")).unwrap();
        let secret = &keys[2].to_bytes()[..32];
        assert!(!file.windows(32).any(|part| part == secret));

        // If the newest is damaged, no older one takes its place.
        fs::write(folder.path().join("recording-keys").join("3.rwkey"), "x").unwrap();
        let kept = chain.load().unwrap();
        assert!(kept.current.is_none() && kept.is_damaged);
        assert_eq!(kept.older.len(), 2);
        chain.keep(&keys[2]).unwrap();
        assert!(same(chain.load().unwrap().current.as_ref().unwrap(), &keys[2]));
    }
}
