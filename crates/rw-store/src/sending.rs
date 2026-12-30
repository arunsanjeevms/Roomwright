use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use redb::{Database, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition};
use serde::{Deserialize, Serialize};

use crate::StoreError;

const SENT: TableDefinition<u64, &[u8]> = TableDefinition::new("sent-1");
const EVENTS: TableDefinition<u64, &str> = TableDefinition::new("events-1");

/// What is known about a recording and the storage outside the room.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SentMark {
    /// The teacher chose it by hand, whenever it was made.
    Wanted,
    Sent {
        /// In milliseconds since 1970.
        at: i64,
        /// Where it is now, in words for people.
        place: String,
    },
    /// Its file was gone before it could be sent.
    Gone,
}

/// Remembers which recordings have been sent, by their numbers in the index.
pub struct SentBook {
    db: Database,
    marks: Mutex<HashMap<u64, SentMark>>,
}

impl SentBook {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let db = Database::create(path).map_err(redb::Error::from)?;
        let write = db.begin_write().map_err(redb::Error::from)?;
        let mut marks = HashMap::new();
        {
            let table = write.open_table(SENT).map_err(redb::Error::from)?;
            for entry in table.iter().map_err(redb::Error::from)? {
                let (key, value) = entry.map_err(redb::Error::from)?;
                marks.insert(key.value(), postcard::from_bytes(value.value())?);
            }
        }
        write.commit().map_err(redb::Error::from)?;
        Ok(Self { db, marks: Mutex::new(marks) })
    }

    pub fn marks(&self) -> MutexGuard<'_, HashMap<u64, SentMark>> {
        self.marks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn mark(&self, id: u64, mark: SentMark) -> Result<(), StoreError> {
        self.write(id, Some(&mark))?;
        self.marks().insert(id, mark);
        Ok(())
    }

    /// The recording is gone, or isn't wanted any more.
    pub fn forget(&self, id: u64) -> Result<(), StoreError> {
        if self.marks().contains_key(&id) {
            self.write(id, None)?;
            self.marks().remove(&id);
        }
        Ok(())
    }

    fn write(&self, id: u64, mark: Option<&SentMark>) -> Result<(), StoreError> {
        let write = self.db.begin_write().map_err(redb::Error::from)?;
        {
            let mut table = write.open_table(SENT).map_err(redb::Error::from)?;
            match mark {
                Some(mark) => {
                    let bytes = postcard::to_stdvec(mark)?;
                    table.insert(id, bytes.as_slice()).map_err(redb::Error::from)?;
                }
                None => drop(table.remove(id).map_err(redb::Error::from)?),
            }
        }
        write.commit().map_err(redb::Error::from)?;
        Ok(())
    }
}

/// Events that still have to be told, in the order in which they happened.
#[derive(Clone)]
pub struct Outbox {
    db: Arc<Database>,
}

impl Outbox {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let db = Database::create(path).map_err(redb::Error::from)?;
        let write = db.begin_write().map_err(redb::Error::from)?;
        write.open_table(EVENTS).map_err(redb::Error::from)?;
        write.commit().map_err(redb::Error::from)?;
        Ok(Self { db: Arc::new(db) })
    }

    /// Adds events. If there are more than `most` afterwards, the oldest go. Returns how
    /// many there are now, and how many had to go.
    pub fn add(&self, events: &[String], most: u64) -> Result<(u64, u64), StoreError> {
        let write = self.db.begin_write().map_err(redb::Error::from)?;
        let (count, gone);
        {
            let mut table = write.open_table(EVENTS).map_err(redb::Error::from)?;
            let last = table.last().map_err(redb::Error::from)?.map(|(key, _)| key.value());
            let first = last.map_or(0, |last| last + 1);
            for (number, event) in (first..).zip(events) {
                table.insert(number, event.as_str()).map_err(redb::Error::from)?;
            }
            let all = table.len().map_err(redb::Error::from)?;
            gone = all.saturating_sub(most);
            for _ in 0..gone {
                table.pop_first().map_err(redb::Error::from)?;
            }
            count = all - gone;
        }
        write.commit().map_err(redb::Error::from)?;
        Ok((count, gone))
    }

    /// The oldest event and its number.
    pub fn first(&self) -> Result<Option<(u64, String)>, StoreError> {
        let read = self.db.begin_read().map_err(redb::Error::from)?;
        let table = read.open_table(EVENTS).map_err(redb::Error::from)?;
        let first = table.first().map_err(redb::Error::from)?;
        Ok(first.map(|(key, value)| (key.value(), value.value().to_owned())))
    }

    pub fn count(&self) -> Result<u64, StoreError> {
        let read = self.db.begin_read().map_err(redb::Error::from)?;
        let table = read.open_table(EVENTS).map_err(redb::Error::from)?;
        Ok(table.len().map_err(redb::Error::from)?)
    }

    pub fn remove(&self, number: u64) -> Result<(), StoreError> {
        self.change(|table| table.remove(number).map(drop))
    }

    pub fn clear(&self) -> Result<(), StoreError> {
        self.change(|table| table.retain(|_, _| false))
    }

    fn change(
        &self,
        change: impl FnOnce(&mut redb::Table<'_, u64, &str>) -> Result<(), redb::StorageError>,
    ) -> Result<(), StoreError> {
        let write = self.db.begin_write().map_err(redb::Error::from)?;
        change(&mut write.open_table(EVENTS).map_err(redb::Error::from)?)
            .map_err(redb::Error::from)?;
        write.commit().map_err(redb::Error::from)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_sent_is_remembered() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("sent.redb");
        let sent = SentMark::Sent { at: 1000, place: "hill-school".into() };
        {
            let book = SentBook::open(&path).unwrap();
            book.mark(1, SentMark::Wanted).unwrap();
            book.mark(2, SentMark::Gone).unwrap();
            book.mark(1, sent.clone()).unwrap();
            book.forget(2).unwrap();
            book.forget(3).unwrap();
            assert_eq!(*book.marks(), HashMap::from([(1, sent.clone())]));
        }
        assert_eq!(*SentBook::open(&path).unwrap().marks(), HashMap::from([(1, sent)]));
    }

    #[test]
    fn events_wait_in_their_order_and_the_oldest_go_first() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("events.redb");
        let events = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect::<Vec<_>>();
        {
            let outbox = Outbox::open(&path).unwrap();
            assert_eq!(outbox.first().unwrap(), None);
            assert_eq!(outbox.add(&events(&["a", "b"]), 3).unwrap(), (2, 0));
            assert_eq!(outbox.add(&events(&["c", "d"]), 3).unwrap(), (3, 1));
        }
        let outbox = Outbox::open(&path).unwrap();
        let (number, event) = outbox.first().unwrap().unwrap();
        assert_eq!(event, "b");
        outbox.remove(number).unwrap();
        assert_eq!(outbox.first().unwrap().unwrap().1, "c");
        assert_eq!(outbox.count().unwrap(), 2);
        outbox.clear().unwrap();
        assert_eq!((outbox.count().unwrap(), outbox.first().unwrap()), (0, None));
    }
}
