//! Keeps the secrets of the storage, of the system that hears about events, and of the
//! shared history.
//!
//! Windows seals the files for this user, and nothing about them is in the settings.

use std::{fs, io, path::PathBuf};

use rw_console::KeptSecret;
use rw_win::secrets::{Scope, SecretFile, SecretFileError};

use crate::storage::SecretFor;

pub struct SecretFiles {
    folder: PathBuf,
}

impl SecretFiles {
    pub fn new(console_folder: impl Into<PathBuf>) -> Self {
        Self { folder: console_folder.into() }
    }

    fn path(&self, what: SecretFor) -> PathBuf {
        self.folder.join(match what {
            SecretFor::Storage => "storage.rwkey",
            SecretFor::Events => "events.rwkey",
            SecretFor::History => "history.rwkey",
        })
    }

    fn file(&self, what: SecretFor) -> SecretFile {
        let purpose = match what {
            SecretFor::Storage => "storage for recordings",
            SecretFor::Events => "events for other systems",
            SecretFor::History => "shared history",
        };
        SecretFile::new(self.path(what), purpose, Scope::User)
    }

    /// Nothing if there is none, or if Windows can't open it any more.
    pub fn load(&self, what: SecretFor) -> KeptSecret {
        let bytes = self.file(what).load().unwrap_or_else(|error| {
            tracing::error!(%error, "a secret can't be read");
            None
        });
        bytes.and_then(|bytes| KeptSecret::from_bytes(&bytes)).unwrap_or_default()
    }

    pub fn keep(&self, what: SecretFor, kept: &KeptSecret) -> Result<(), SecretFileError> {
        let is_needed = match what {
            SecretFor::Storage | SecretFor::History => false,
            // The address is as secret as the rest.
            SecretFor::Events => !kept.purpose.is_empty(),
        };
        if is_needed || !kept.secret.is_empty() {
            return self.file(what).replace(&kept.to_bytes());
        }
        let path = self.path(what);
        match fs::remove_file(&path) {
            Err(source) if source.kind() != io::ErrorKind::NotFound => {
                Err(SecretFileError::File { path, source })
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use rw_console::Secret;

    use super::*;

    #[test]
    fn secrets_stay_until_nobody_needs_them() {
        let folder = tempfile::tempdir().unwrap();
        let files = SecretFiles::new(folder.path());
        assert_eq!(files.load(SecretFor::Storage), KeptSecret::default());
        let kept = |purpose: &str, secret: &str| KeptSecret {
            purpose: purpose.into(),
            secret: Secret::new(secret),
        };
        let (storage, events) = (kept("S3 of the school", "blue whale"), kept("https://x", ""));
        files.keep(SecretFor::Storage, &storage).unwrap();
        files.keep(SecretFor::Events, &events).unwrap();
        assert_eq!(files.load(SecretFor::Storage), storage);
        assert_eq!(files.load(SecretFor::Events), events);
        let sealed = fs::read(folder.path().join("storage.rwkey")).unwrap();
        assert!(!sealed.windows(5).any(|part| part == b"whale" || part == b"schoo"));
        // One can't take the place of the other.
        fs::copy(folder.path().join("storage.rwkey"), folder.path().join("events.rwkey")).unwrap();
        assert_eq!(files.load(SecretFor::Events), KeptSecret::default());

        files.keep(SecretFor::Storage, &kept("", "")).unwrap();
        files.keep(SecretFor::Storage, &kept("", "")).unwrap();
        files.keep(SecretFor::Events, &kept("", "")).unwrap();
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
    }
}
