//! Remembers which entries of a file still have to go to the history that several consoles
//! share. It is written together with the entries themselves, so none is left out when the
//! power goes.

use redb::{
    Database, ReadTransaction, ReadableDatabase, ReadableTable, ReadableTableMetadata,
    TableDefinition, WriteTransaction,
};
use serde::{Serialize, de::DeserializeOwned};

use crate::StoreError;

/// Where each entry is that waits, in the order in which they came.
const WAITING: TableDefinition<u64, &[u8]> = TableDefinition::new("waiting-1");
/// One entry, under zero: whether anything has to wait, and the next number. Numbers are
/// never used twice, or something new could be taken for what was sent a moment ago.
const STATE: TableDefinition<u8, (bool, u64)> = TableDefinition::new("sharing-1");

fn failed(error: impl Into<redb::Error>) -> StoreError {
    StoreError::Database(error.into())
}

/// Some entries that wait.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting<T> {
    /// The number of the last one, for [`crate::UsageHistory::shared`] and the like.
    pub until: u64,
    /// Those that are still here. Somebody may have deleted some in the meantime.
    pub entries: Vec<T>,
}

pub(crate) fn prepare(write: &WriteTransaction) -> Result<(), StoreError> {
    write.open_table(WAITING).map_err(failed)?;
    write.open_table(STATE).map_err(failed)?;
    Ok(())
}

fn state(write: &WriteTransaction) -> Result<(bool, u64), StoreError> {
    let table = write.open_table(STATE).map_err(failed)?;
    let state = table.get(0).map_err(failed)?;
    Ok(state.map_or((false, 0), |state| state.value()))
}

/// Has these wait, if anything has to.
pub(crate) fn put<P: Serialize>(
    write: &WriteTransaction,
    places: impl IntoIterator<Item = P>,
) -> Result<(), StoreError> {
    let (is_on, next) = state(write)?;
    if is_on { append(write, next, places) } else { Ok(()) }
}

fn append<P: Serialize>(
    write: &WriteTransaction,
    mut next: u64,
    places: impl IntoIterator<Item = P>,
) -> Result<(), StoreError> {
    let mut table = write.open_table(WAITING).map_err(failed)?;
    for place in places {
        let place = postcard::to_stdvec(&place)?;
        table.insert(next, place.as_slice()).map_err(failed)?;
        next += 1;
    }
    let mut table = write.open_table(STATE).map_err(failed)?;
    table.insert(0, (true, next)).map_err(failed)?;
    Ok(())
}

/// From now on everything new has to wait, and so does all that is here already. Or
/// nothing has to any more.
pub(crate) fn switch<P: Serialize>(
    db: &Database,
    is_on: bool,
    all: impl FnOnce(&WriteTransaction) -> Result<Vec<P>, StoreError>,
) -> Result<(), StoreError> {
    let write = db.begin_write().map_err(failed)?;
    let (was_on, next) = state(&write)?;
    if was_on == is_on {
        return write.abort().map_err(failed);
    }
    if is_on {
        append(&write, next, all(&write)?)?;
    } else {
        let mut table = write.open_table(WAITING).map_err(failed)?;
        table.retain(|_, _| false).map_err(failed)?;
        let mut table = write.open_table(STATE).map_err(failed)?;
        table.insert(0, (false, next)).map_err(failed)?;
    }
    write.commit().map_err(failed)
}

/// The first few that wait. `None` if nothing does.
pub(crate) fn first<P: DeserializeOwned, T>(
    read: &ReadTransaction,
    most: usize,
    mut find: impl FnMut(P) -> Result<Option<T>, StoreError>,
) -> Result<Option<Waiting<T>>, StoreError> {
    let table = read.open_table(WAITING).map_err(failed)?;
    let (mut until, mut entries) = (None, Vec::new());
    for entry in table.iter().map_err(failed)?.take(most) {
        let (number, place) = entry.map_err(failed)?;
        until = Some(number.value());
        entries.extend(find(postcard::from_bytes(place.value())?)?);
    }
    Ok(until.map(|until| Waiting { until, entries }))
}

/// These have arrived, or nobody wants them.
pub(crate) fn done(db: &Database, until: u64) -> Result<(), StoreError> {
    let write = db.begin_write().map_err(failed)?;
    {
        let mut table = write.open_table(WAITING).map_err(failed)?;
        table.retain_in(..=until, |_, _| false).map_err(failed)?;
    }
    write.commit().map_err(failed)
}

pub(crate) fn count(db: &Database) -> Result<u64, StoreError> {
    let read = db.begin_read().map_err(failed)?;
    read.open_table(WAITING).map_err(failed)?.len().map_err(failed)
}
