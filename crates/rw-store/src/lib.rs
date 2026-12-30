//! Settings, history and the action log.
//!
//! Settings are readable TOML. The action log is a small transactional database,
//! so a power cut can't corrupt it.

mod actions;
mod equipment;
mod files;
mod logfile;
mod recordings;
mod sending;
mod settings;
mod usage;
mod waiting;

pub use actions::{ActionLog, ActionRecord, ActionWriter, LoggedAction, Outcome};
pub use equipment::{EquipmentBook, KnownEquipment};
pub use files::{
    file_name, is_from_internet, is_in_use, mark_from_internet, move_over, reserve_name, save_new,
    split_name, with_free_name,
};
pub use logfile::open_log;
pub use recordings::{RecordedAs, RecordingEntry, RecordingIndex};
pub use sending::{Outbox, SentBook, SentMark};
pub use settings::{Loaded, Origin, SettingsFile};
pub use usage::{CollectedNote, UsageHistory, UsageLog};
pub use waiting::Waiting;

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("could not read or write {path}: {source}")]
    File { path: PathBuf, source: std::io::Error },
    #[error("settings could not be converted to text: {0}")]
    Format(#[from] toml::ser::Error),
    #[error("the database failed: {0}")]
    Database(#[from] redb::Error),
    #[error("an entry could not be stored or read: {0}")]
    Record(#[from] postcard::Error),
}

impl StoreError {
    /// Whether another program has the database open.
    pub fn is_in_use(&self) -> bool {
        matches!(self, Self::Database(redb::Error::DatabaseAlreadyOpen))
    }
}
