//! What was done on this PC, for whoever has to look it up later.

use std::{
    path::Path,
    sync::{Arc, Weak},
};

use jiff::Timestamp;
use rw_store::{ActionRecord, ActionWriter, Outcome, StoreError};

/// Shared by everyone who does something here.
pub(crate) struct Logbook {
    /// What this PC is called.
    name: String,
    writer: ActionWriter,
    /// Dropped after everything above, so once it is gone the log is on disk and
    /// closed. The count of whoever shares this falls to zero before that.
    whole: Arc<()>,
}

impl Logbook {
    pub(crate) fn open(name: String, path: &Path) -> Result<Self, StoreError> {
        Ok(Self { name, writer: ActionWriter::open(path)?, whole: Arc::default() })
    }

    pub(crate) fn note(&self, actor: &str, action: &str, detail: String, outcome: Outcome) {
        let record = ActionRecord {
            actor: actor.to_owned(),
            target: self.name.clone(),
            action: action.to_owned(),
            detail,
            outcome,
        };
        self.writer.write(Timestamp::now(), record);
    }

    /// Can't be upgraded any more once the log is closed and on disk.
    pub(crate) fn whole(&self) -> Weak<()> {
        Arc::downgrade(&self.whole)
    }
}
