//! What a console knows about the hardware of its PCs, also while they are away.

use std::{
    collections::HashMap,
    path::Path,
    sync::mpsc,
    thread::{self, JoinHandle},
    time::Duration,
};

use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use rw_proto::{EquipmentState, PublicKey};
use serde::{Deserialize, Serialize};

use crate::StoreError;

const PCS: TableDefinition<[u8; 32], &[u8]> = TableDefinition::new("equipment-1");

/// When a whole class arrives, one write to the disk is enough for everybody.
const COME_TOGETHER: Duration = Duration::from_millis(300);

fn failed(error: impl Into<redb::Error>) -> StoreError {
    StoreError::Database(error.into())
}

/// What a PC has told, and when it was last connected.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownEquipment {
    /// In milliseconds since 1970.
    pub heard: i64,
    pub state: EquipmentState,
}

type News = (PublicKey, Option<KnownEquipment>);

/// Writes on a thread of its own, so that nobody has to wait for the disk. Dropping it
/// writes what is left first.
pub struct EquipmentBook {
    news: Option<mpsc::Sender<News>>,
    thread: Option<JoinHandle<()>>,
}

impl EquipmentBook {
    /// Opens it and reads what is in it.
    pub fn open(
        path: impl AsRef<Path>,
    ) -> Result<(Self, HashMap<PublicKey, KnownEquipment>), StoreError> {
        let db = Database::create(path).map_err(failed)?;
        let write = db.begin_write().map_err(failed)?;
        write.open_table(PCS).map_err(failed)?;
        write.commit().map_err(failed)?;
        let known = read(&db)?;
        let (news, inbox) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("rw-equipment".into())
            .spawn(move || write_all(&db, &inbox))
            .map_err(failed)?;
        Ok((Self { news: Some(news), thread: Some(thread) }, known))
    }

    /// Remembers this about a PC, or `None` to forget it.
    pub fn write(&self, pc: PublicKey, known: Option<KnownEquipment>) {
        if self.news.as_ref().is_none_or(|news| news.send((pc, known)).is_err()) {
            tracing::error!("what is known about equipment can't be kept any more");
        }
    }
}

impl Drop for EquipmentBook {
    fn drop(&mut self) {
        self.news = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn read(db: &Database) -> Result<HashMap<PublicKey, KnownEquipment>, StoreError> {
    let read = db.begin_read().map_err(failed)?;
    let table = read.open_table(PCS).map_err(failed)?;
    let mut known = HashMap::new();
    for entry in table.iter().map_err(failed)? {
        let (pc, value) = entry.map_err(failed)?;
        known.insert(PublicKey(pc.value()), postcard::from_bytes(value.value())?);
    }
    Ok(known)
}

fn write_all(db: &Database, inbox: &mpsc::Receiver<News>) {
    while let Ok((pc, known)) = inbox.recv() {
        let mut latest = HashMap::from([(pc, known)]);
        while let Ok((pc, known)) = inbox.recv_timeout(COME_TOGETHER) {
            latest.insert(pc, known);
        }
        if let Err(error) = write(db, &latest) {
            tracing::error!(%error, "what is known about equipment can't be kept");
        }
    }
}

fn write(
    db: &Database,
    latest: &HashMap<PublicKey, Option<KnownEquipment>>,
) -> Result<(), StoreError> {
    let write = db.begin_write().map_err(failed)?;
    {
        let mut table = write.open_table(PCS).map_err(failed)?;
        for (pc, known) in latest {
            match known {
                Some(known) => {
                    let bytes = postcard::to_stdvec(known)?;
                    table.insert(pc.0, bytes.as_slice()).map_err(failed)?;
                }
                None => {
                    table.remove(pc.0).map_err(failed)?;
                }
            }
        }
    }
    write.commit().map_err(failed)
}

#[cfg(test)]
mod tests {
    use rw_proto::{ListedPart, Loss, Part, PartKind, Standing};

    use super::*;

    #[test]
    fn a_pc_that_never_comes_back_is_still_known() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("equipment.redb");
        let part = Part {
            kind: PartKind::Memory,
            id: "board:x:1".into(),
            name: "Halden DDR4-3200".into(),
            serial: Some("H8A1".into()),
            place: None,
            size: Some(8 << 30),
        };
        let loss = Loss { last_seen: 1, noticed: 2, last_user: None };
        let standing = Standing::Missing(loss);
        let parts = vec![ListedPart { part, standing }];
        let state = EquipmentState { since: Some(1), parts, ..EquipmentState::default() };
        let known = |heard| KnownEquipment { heard, state: state.clone() };
        let [here, removed] = [1, 2].map(|id| PublicKey([id; 32]));

        let (book, before) = EquipmentBook::open(&path).unwrap();
        assert!(before.is_empty());
        for heard in 1..=100 {
            book.write(here, Some(known(heard)));
        }
        book.write(removed, Some(known(1)));
        book.write(removed, None);
        drop(book);
        let (_book, after) = EquipmentBook::open(&path).unwrap();
        assert_eq!(after, HashMap::from([(here, known(100))]));
    }
}
