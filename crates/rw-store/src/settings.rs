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
