use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};

use crate::StoreError;

const RECORDINGS: TableDefinition<u64, &[u8]> = TableDefinition::new("recordings-1");

/// What a recording is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecordedAs {
    Film,
    /// A folder full of pictures instead of one file.
    Pictures,
    /// A conversation with the student. There is nothing to see.
    Voices,
}

/// One recording that was made here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingEntry {
    /// The key of the PC whose screen it shows, or whose user can be heard.
    pub pc: [u8; 32],
    /// What the teacher called that PC at the time.
    pub name: String,
    /// Who was signed in when it began.
    pub user: Option<String>,
    pub path: PathBuf,
    pub what: RecordedAs,
    pub is_sealed: bool,
    /// In milliseconds since 1970.
    pub began: i64,
    /// In milliseconds. `None` while it is still going on, or if nobody finished it.
    pub length: Option<u64>,
    pub bytes: u64,
}

/// Knows every recording that was made here, so that only those are ever deleted.
#[derive(Clone)]
pub struct RecordingIndex {
    db: Arc<Database>,
}

impl RecordingIndex {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let db = Database::create(path).map_err(redb::Error::from)?;
        // Create the table now, so reading an empty list isn't an error.
        let write = db.begin_write().map_err(redb::Error::from)?;
        write.open_table(RECORDINGS).map_err(redb::Error::from)?;
        write.commit().map_err(redb::Error::from)?;
        Ok(Self { db: Arc::new(db) })
    }

    /// Returns the number of the new entry. No later one gets the same.
    pub fn add(&self, entry: &RecordingEntry) -> Result<u64, StoreError> {
        let bytes = postcard::to_stdvec(entry)?;
        let write = self.db.begin_write().map_err(redb::Error::from)?;
        let id = {
            let mut table = write.open_table(RECORDINGS).map_err(redb::Error::from)?;
            let last = table.last().map_err(redb::Error::from)?.map(|(key, _)| key.value());
            // Counting from the time keeps a number from being used again after the
            // latest entry has been deleted.
            let id = last.map_or(0, |last| last + 1).max(entry.began.max(0) as u64);
            table.insert(id, bytes.as_slice()).map_err(redb::Error::from)?;
            id
        };
        write.commit().map_err(redb::Error::from)?;
        Ok(id)
    }

    /// Notes how long a recording has become, and how large.
    pub fn finish(&self, id: u64, length: u64, bytes: u64) -> Result<(), StoreError> {
        let write = self.db.begin_write().map_err(redb::Error::from)?;
        {
            let mut table = write.open_table(RECORDINGS).map_err(redb::Error::from)?;
            let entry = table.get(id).map_err(redb::Error::from)?;
            let entry = entry.map(|it| postcard::from_bytes::<RecordingEntry>(it.value()));
            if let Some(mut entry) = entry.transpose()? {
                (entry.length, entry.bytes) = (Some(length), bytes);
                let bytes = postcard::to_stdvec(&entry)?;
                table.insert(id, bytes.as_slice()).map_err(redb::Error::from)?;
            }
        }
        write.commit().map_err(redb::Error::from)?;
        Ok(())
    }

    pub fn remove(&self, id: u64) -> Result<(), StoreError> {
        let write = self.db.begin_write().map_err(redb::Error::from)?;
        write
            .open_table(RECORDINGS)
            .map_err(redb::Error::from)?
            .remove(id)
            .map_err(redb::Error::from)?;
        write.commit().map_err(redb::Error::from)?;
        Ok(())
    }

    pub fn get(&self, id: u64) -> Result<Option<RecordingEntry>, StoreError> {
        let read = self.db.begin_read().map_err(redb::Error::from)?;
        let table = read.open_table(RECORDINGS).map_err(redb::Error::from)?;
        let entry = table.get(id).map_err(redb::Error::from)?;
        Ok(entry.map(|entry| postcard::from_bytes(entry.value())).transpose()?)
    }

    /// Every recording with its number, newest first.
    pub fn all(&self) -> Result<Vec<(u64, RecordingEntry)>, StoreError> {
        let read = self.db.begin_read().map_err(redb::Error::from)?;
        let table = read.open_table(RECORDINGS).map_err(redb::Error::from)?;
        let mut found = Vec::new();
        for entry in table.iter().map_err(redb::Error::from)?.rev() {
            let (key, value) = entry.map_err(redb::Error::from)?;
            found.push((key.value(), postcard::from_bytes(value.value())?));
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(began: i64) -> RecordingEntry {
        RecordingEntry {
            pc: [7; 32],
            name: "Amira".into(),
            user: Some("akhan".into()),
            path: r"R:\2026-12-29\Amira 10.15.03.mp4".into(),
            what: RecordedAs::Film,
            is_sealed: true,
            began,
            length: None,
            bytes: 0,
        }
    }

    #[test]
    fn recordings_are_listed_finished_and_forgotten() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("recordings.redb");
        let index = RecordingIndex::open(&path).unwrap();
        let [first, second, third] = [1000, 1000, 900].map(|at| index.add(&entry(at)).unwrap());
        assert!(first < second && second < third);
        index.finish(second, 61_000, 4096).unwrap();
        index.finish(99, 1, 1).unwrap();
        index.remove(first).unwrap();
        drop(index);

        let index = RecordingIndex::open(&path).unwrap();
        let finished = RecordingEntry { length: Some(61_000), bytes: 4096, ..entry(1000) };
        assert_eq!(index.all().unwrap(), [(third, entry(900)), (second, finished.clone())]);
        assert_eq!(index.get(second).unwrap(), Some(finished));
        assert_eq!(index.get(first).unwrap(), None);
        // A number that belonged to a deleted one doesn't come back.
        index.remove(third).unwrap();
        assert!(index.add(&entry(5000)).unwrap() > third);
    }
}
