use std::{
    path::Path,
    sync::{Arc, mpsc},
    thread::{self, JoinHandle},
};

use jiff::Timestamp;
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};

use crate::StoreError;

/// Keyed by time in milliseconds, then by a counter for actions that share one.
const ACTIONS: TableDefinition<(i64, u32), &[u8]> = TableDefinition::new("actions-1");

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Done,
    Refused(String),
}

/// One thing a teacher did, or tried to do, to a student PC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRecord {
    pub actor: String,
    pub target: String,
    /// A stable name such as `look.view.open`.
    pub action: String,
    pub detail: String,
    pub outcome: Outcome,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoggedAction {
    pub at: Timestamp,
    pub record: ActionRecord,
}

/// The permanent record of who did what. Both sides keep one, so neither a
/// teacher nor a student has to take the other's word for it.
#[derive(Clone)]
pub struct ActionLog {
    db: Arc<Database>,
}

impl ActionLog {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let db = Database::create(path).map_err(redb::Error::from)?;
        // Create the table now, so reading an empty log isn't an error.
        let write = db.begin_write().map_err(redb::Error::from)?;
        write.open_table(ACTIONS).map_err(redb::Error::from)?;
        write.commit().map_err(redb::Error::from)?;
        Ok(Self { db: Arc::new(db) })
    }

    pub fn append(&self, at: Timestamp, record: &ActionRecord) -> Result<(), StoreError> {
        self.append_all(&[LoggedAction { at, record: record.clone() }])
    }

    /// Stores several actions in one go, which costs no more than storing one.
    pub fn append_all(&self, actions: &[LoggedAction]) -> Result<(), StoreError> {
        let write = self.db.begin_write().map_err(redb::Error::from)?;
        {
            let mut table = write.open_table(ACTIONS).map_err(redb::Error::from)?;
            for LoggedAction { at, record } in actions {
                let bytes = postcard::to_stdvec(record)?;
                let ms = at.as_millisecond();
                let last = table
                    .range((ms, 0)..=(ms, u32::MAX))
                    .map_err(redb::Error::from)?
                    .next_back()
                    .transpose()
                    .map_err(redb::Error::from)?
                    .map(|(key, _)| key.value().1);
                let next = last.map_or(0, |n| n.saturating_add(1));
                table.insert((ms, next), bytes.as_slice()).map_err(redb::Error::from)?;
            }
        }
        write.commit().map_err(redb::Error::from)?;
        Ok(())
    }

    /// Actions from `from` up to but not including `to`, newest first.
    pub fn between(
        &self,
        from: Timestamp,
        to: Timestamp,
        limit: usize,
    ) -> Result<Vec<LoggedAction>, StoreError> {
        let read = self.db.begin_read().map_err(redb::Error::from)?;
        let table = read.open_table(ACTIONS).map_err(redb::Error::from)?;
        let range = (from.as_millisecond(), 0)..(to.as_millisecond(), 0);
        let mut found = Vec::new();
        if range.start >= range.end {
            return Ok(found);
        }
        for entry in table.range(range).map_err(redb::Error::from)?.rev().take(limit) {
            let (key, value) = entry.map_err(redb::Error::from)?;
            let at = Timestamp::from_millisecond(key.value().0).unwrap_or(Timestamp::UNIX_EPOCH);
            found.push(LoggedAction { at, record: postcard::from_bytes(value.value())? });
        }
        Ok(found)
    }

    /// Deletes actions older than `before` and returns how many there were.
    pub fn prune(&self, before: Timestamp) -> Result<usize, StoreError> {
        let write = self.db.begin_write().map_err(redb::Error::from)?;
        let mut removed = 0;
        {
            let mut table = write.open_table(ACTIONS).map_err(redb::Error::from)?;
            table
                .retain_in(..(before.as_millisecond(), 0), |_, _| {
                    removed += 1;
                    false
                })
                .map_err(redb::Error::from)?;
        }
        write.commit().map_err(redb::Error::from)?;
        Ok(removed)
    }
}
