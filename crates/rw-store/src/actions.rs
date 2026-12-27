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
