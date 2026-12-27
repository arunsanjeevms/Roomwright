use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Write},
    marker::PhantomData,
    path::{Path, PathBuf},
};

use serde::{Serialize, de::DeserializeOwned};

use crate::StoreError;

/// Where loaded settings came from, so the app can tell the user when something
/// went wrong instead of quietly resetting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    File,
    /// The main file was missing or damaged, so the previous version was used.
    Backup,
    /// Nothing usable was found.
    Default,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded<T> {
    pub value: T,
    pub origin: Origin,
    /// Set when a damaged file was found and kept for inspection.
    pub damaged: Option<PathBuf>,
}

/// A TOML settings file that always has a good copy on disk.
///
/// Saving writes a new file completely before swapping it in, and keeps the
/// previous version as a backup.
#[derive(Clone, Debug)]
pub struct SettingsFile<T> {
    path: PathBuf,
    kind: PhantomData<fn() -> T>,
}

impl<T: Serialize + DeserializeOwned + Default> SettingsFile<T> {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into(), kind: PhantomData }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<Loaded<T>, StoreError> {
        let mut damaged = None;
        match self.read(&self.path)? {
            Contents::Good(value) => {
                return Ok(Loaded { value, origin: Origin::File, damaged });
            }
            Contents::Damaged => damaged = Some(self.set_aside()?),
            Contents::Missing => {}
        }
        Ok(match self.read(&self.sibling("bak"))? {
            Contents::Good(value) => Loaded { value, origin: Origin::Backup, damaged },
            _ => Loaded { value: T::default(), origin: Origin::Default, damaged },
        })
    }

    pub fn save(&self, value: &T) -> Result<(), StoreError> {
        let text = toml::to_string_pretty(value)?;
        if let Some(folder) = self.path.parent() {
            fs::create_dir_all(folder).map_err(|e| failed(folder, e))?;
        }
        let new = self.sibling("new");
        write_through(&new, text.as_bytes()).map_err(|e| failed(&new, e))?;
        match fs::rename(&self.path, self.sibling("bak")) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(failed(&self.path, e)),
            _ => {}
        }
        fs::rename(&new, &self.path).map_err(|e| failed(&self.path, e))
    }

    fn read(&self, path: &Path) -> Result<Contents<T>, StoreError> {
        match fs::read(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Contents::Missing),
            Err(e) => Err(failed(path, e)),
            Ok(bytes) => {
                let parsed = std::str::from_utf8(&bytes).ok().and_then(|t| toml::from_str(t).ok());
                Ok(parsed.map_or(Contents::Damaged, Contents::Good))
            }
        }
    }

    /// Moves a damaged file out of the way, so the next save can't destroy it.
    fn set_aside(&self) -> Result<PathBuf, StoreError> {
        let kept = self.sibling("damaged");
        fs::rename(&self.path, &kept).map_err(|e| failed(&self.path, e))?;
        tracing::warn!(kept = %kept.display(), "settings file was damaged");
        Ok(kept)
    }

    fn sibling(&self, suffix: &str) -> PathBuf {
        let mut name = self.path.file_name().map_or_else(OsString::new, ToOwned::to_owned);
        name.push(".");
        name.push(suffix);
        self.path.with_file_name(name)
    }
}

enum Contents<T> {
    Good(T),
    Damaged,
    Missing,
}

fn write_through(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    // Without this, a power cut could leave the renamed file empty.
    file.sync_all()
}

fn failed(path: &Path, source: io::Error) -> StoreError {
    StoreError::File { path: path.to_owned(), source }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    struct Sample {
        room: String,
        desks: Vec<u16>,
    }

    fn sample(room: &str) -> Sample {
        Sample { room: room.into(), desks: vec![1, 2, 3] }
    }

    fn file() -> (tempfile::TempDir, SettingsFile<Sample>) {
        let folder = tempfile::tempdir().unwrap();
        let settings = SettingsFile::new(folder.path().join("inner").join("console.toml"));
        (folder, settings)
    }

    #[test]
    fn first_run_gives_defaults() {
        let (_folder, settings) = file();
        let loaded = settings.load().unwrap();
        assert_eq!((loaded.value, loaded.origin), (Sample::default(), Origin::Default));
        assert_eq!(loaded.damaged, None);
    }

    #[test]
    fn saved_settings_come_back() {
        let (_folder, settings) = file();
        settings.save(&sample("Lab 1")).unwrap();
        settings.save(&sample("Lab 2")).unwrap();
        let loaded = settings.load().unwrap();
        assert_eq!((loaded.value, loaded.origin), (sample("Lab 2"), Origin::File));
    }

    #[test]
    fn a_damaged_file_falls_back_to_the_backup_and_is_kept() {
        let (_folder, settings) = file();
        settings.save(&sample("Lab 1")).unwrap();
        settings.save(&sample("Lab 2")).unwrap();
        for damage in [&b"room = \"Lab"[..], &[0xFF, 0x00, 0xFE], b""] {
            fs::write(settings.path(), damage).unwrap();
            let loaded = settings.load().unwrap();
            assert_eq!((loaded.value, loaded.origin), (sample("Lab 1"), Origin::Backup));
            assert_eq!(fs::read(loaded.damaged.unwrap()).unwrap(), damage);
        }
    }

    #[test]
    fn stopping_at_any_point_during_a_save_loses_nothing_older() {
        let (_folder, settings) = file();
        settings.save(&sample("Lab 1")).unwrap();

        // Stopped while writing the new file.
        fs::write(settings.sibling("new"), b"room = \"half").unwrap();
        assert_eq!(settings.load().unwrap().value, sample("Lab 1"));

        // Stopped between the two renames.
        fs::rename(settings.path(), settings.sibling("bak")).unwrap();
        let loaded = settings.load().unwrap();
        assert_eq!((loaded.value, loaded.origin), (sample("Lab 1"), Origin::Backup));

        settings.save(&sample("Lab 2")).unwrap();
        assert_eq!(settings.load().unwrap().value, sample("Lab 2"));
    }

    #[test]
    fn two_damaged_files_still_start_the_app() {
        let (_folder, settings) = file();
        settings.save(&sample("Lab 1")).unwrap();
        settings.save(&sample("Lab 2")).unwrap();
        fs::write(settings.path(), b"?").unwrap();
        fs::write(settings.sibling("bak"), b"?").unwrap();
        let loaded = settings.load().unwrap();
        assert_eq!(loaded.origin, Origin::Default);
        assert!(loaded.damaged.is_some());
    }
}
