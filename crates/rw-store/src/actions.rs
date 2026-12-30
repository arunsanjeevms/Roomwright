use std::{
    path::Path,
    sync::{Arc, mpsc},
    thread::{self, JoinHandle},
};

use jiff::Timestamp;
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};

use crate::{StoreError, Waiting, waiting};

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
        waiting::prepare(&write)?;
        write.commit().map_err(redb::Error::from)?;
        Ok(Self { db: Arc::new(db) })
    }

    pub fn append(&self, at: Timestamp, record: &ActionRecord) -> Result<(), StoreError> {
        self.append_all(&[LoggedAction { at, record: record.clone() }])
    }

    /// Stores several actions in one go, which costs no more than storing one.
    pub fn append_all(&self, actions: &[LoggedAction]) -> Result<(), StoreError> {
        let write = self.db.begin_write().map_err(redb::Error::from)?;
        let mut places = Vec::with_capacity(actions.len());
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
                places.push((ms, next));
            }
        }
        waiting::put(&write, places)?;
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

    /// Whether actions have to wait here until they have gone to the history that several
    /// consoles share. When it is switched on, all that are here do.
    pub fn share(&self, is_on: bool) -> Result<(), StoreError> {
        waiting::switch(&self.db, is_on, |write| {
            let table = write.open_table(ACTIONS).map_err(redb::Error::from)?;
            let places = table.iter().map_err(redb::Error::from)?;
            places.map(|entry| Ok(entry.map_err(redb::Error::from)?.0.value())).collect()
        })
    }

    /// The first few actions that wait, each with what tells it apart from others at the
    /// same time.
    pub fn to_share(
        &self,
        most: usize,
    ) -> Result<Option<Waiting<(u32, LoggedAction)>>, StoreError> {
        let read = self.db.begin_read().map_err(redb::Error::from)?;
        let table = read.open_table(ACTIONS).map_err(redb::Error::from)?;
        waiting::first(&read, most, |place: (i64, u32)| {
            let Some(record) = table.get(place).map_err(redb::Error::from)? else {
                return Ok(None);
            };
            let at = Timestamp::from_millisecond(place.0).unwrap_or(Timestamp::UNIX_EPOCH);
            // One that can't be read would keep all others from going.
            let record = postcard::from_bytes(record.value()).ok();
            Ok(record.map(|record| (place.1, LoggedAction { at, record })))
        })
    }

    pub fn shared(&self, until: u64) -> Result<(), StoreError> {
        waiting::done(&self.db, until)
    }

    /// How many actions wait.
    pub fn count_to_share(&self) -> Result<u64, StoreError> {
        waiting::count(&self.db)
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

enum Order {
    Write(LoggedAction),
    Flush(mpsc::Sender<()>),
}

/// Writes actions on a thread of its own, in the order they happened, so that
/// nobody has to wait for the disk. Dropping it writes what is left first.
pub struct ActionWriter {
    log: ActionLog,
    orders: Option<mpsc::Sender<Order>>,
    thread: Option<JoinHandle<()>>,
}

/// How many actions one disk write covers at most.
const BATCH: usize = 256;

impl ActionWriter {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let log = ActionLog::open(path)?;
        let (orders, inbox) = mpsc::channel();
        let theirs = log.clone();
        let thread = thread::Builder::new()
            .name("rw-action-log".into())
            .spawn(move || write_all(&theirs, &inbox))
            .map_err(|error| StoreError::Database(redb::Error::Io(error)))?;
        Ok(Self { log, orders: Some(orders), thread: Some(thread) })
    }

    pub fn write(&self, at: Timestamp, record: ActionRecord) {
        self.order(Order::Write(LoggedAction { at, record }));
    }

    /// The log itself, for whoever reads it. What was written a moment ago may be missing.
    pub fn log(&self) -> &ActionLog {
        &self.log
    }

    /// Waits until everything written so far is on the disk.
    pub fn flush(&self) {
        let (done, finished) = mpsc::channel();
        self.order(Order::Flush(done));
        let _ = finished.recv();
    }

    /// Reads back what was logged, including what was written a moment ago.
    pub fn between(
        &self,
        from: Timestamp,
        to: Timestamp,
        limit: usize,
    ) -> Result<Vec<LoggedAction>, StoreError> {
        self.flush();
        self.log.between(from, to, limit)
    }

    fn order(&self, order: Order) {
        if self.orders.as_ref().is_none_or(|orders| orders.send(order).is_err()) {
            tracing::error!("the action log has stopped");
        }
    }
}

impl Drop for ActionWriter {
    fn drop(&mut self) {
        self.orders = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn write_all(log: &ActionLog, inbox: &mpsc::Receiver<Order>) {
    while let Ok(first) = inbox.recv() {
        let mut actions = Vec::new();
        let mut waiting = Vec::new();
        for order in std::iter::once(first).chain(inbox.try_iter()).take(BATCH) {
            match order {
                Order::Write(action) => actions.push(action),
                Order::Flush(done) => waiting.push(done),
            }
        }
        if !actions.is_empty()
            && let Err(error) = log.append_all(&actions)
        {
            tracing::error!(%error, count = actions.len(), "actions could not be logged");
        }
        for done in waiting {
            let _ = done.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use jiff::ToSpan;

    use super::*;

    fn start() -> Timestamp {
        "2026-12-27T09:00:00Z".parse().unwrap()
    }

    fn record(action: &str) -> ActionRecord {
        ActionRecord {
            actor: "Room 12".into(),
            target: "DESK-04".into(),
            action: action.into(),
            detail: String::new(),
            outcome: Outcome::Done,
        }
    }

    fn names(found: &[LoggedAction]) -> Vec<&str> {
        found.iter().map(|a| a.record.action.as_str()).collect()
    }

    #[test]
    fn actions_come_back_newest_first_even_within_one_millisecond() {
        let folder = tempfile::tempdir().unwrap();
        let log = ActionLog::open(folder.path().join("actions.redb")).unwrap();
        for name in ["a", "b", "c"] {
            log.append(start(), &record(name)).unwrap();
        }
        log.append(start() + 1.minute(), &record("d")).unwrap();
        let all = log.between(start(), start() + 1.hour(), 100).unwrap();
        assert_eq!(names(&all), ["d", "c", "b", "a"]);
        assert_eq!(names(&log.between(start(), start() + 1.hour(), 2).unwrap()), ["d", "c"]);
        assert_eq!(names(&log.between(start(), start() + 1.minute(), 9).unwrap()), ["c", "b", "a"]);
    }

    #[test]
    fn a_writer_keeps_everything_in_order_and_lets_go_when_dropped() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("actions.redb");
        let writer = ActionWriter::open(&path).unwrap();
        for number in 0..600 {
            writer.write(start(), record(&number.to_string()));
        }
        let found = writer.between(start(), start() + 1.hour(), 1000).unwrap();
        assert_eq!(found.len(), 600, "reading waits for what was just written");
        assert!(
            names(&found)
                .iter()
                .rev()
                .eq((0..600).map(|n| n.to_string()).collect::<Vec<_>>().iter())
        );

        writer.write(start(), record("last"));
        drop(writer);
        let log = ActionLog::open(&path).unwrap();
        assert_eq!(names(&log.between(start(), start() + 1.hour(), 1).unwrap()), ["last"]);
    }

    #[test]
    fn actions_wait_until_they_are_shared() {
        let folder = tempfile::tempdir().unwrap();
        let writer = ActionWriter::open(folder.path().join("actions.redb")).unwrap();
        writer.write(start(), record("a"));
        writer.write(start(), record("b"));
        writer.flush();
        let log = writer.log();
        assert_eq!(log.to_share(9).unwrap(), None);
        log.share(true).unwrap();
        writer.write(start() + 1.minute(), record("c"));
        writer.flush();
        let waiting = log.to_share(9).unwrap().unwrap();
        let found: Vec<_> = waiting
            .entries
            .iter()
            .map(|(number, it)| (*number, it.record.action.as_str()))
            .collect();
        assert_eq!((waiting.until, found), (2, vec![(0, "a"), (1, "b"), (0, "c")]));
        log.shared(waiting.until).unwrap();
        assert_eq!((log.count_to_share().unwrap(), log.to_share(9).unwrap()), (0, None));
        // Everything is still in the log itself.
        assert_eq!(writer.between(start(), start() + 1.hour(), 9).unwrap().len(), 3);
    }

    #[test]
    fn an_empty_or_backwards_range_finds_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let log = ActionLog::open(folder.path().join("actions.redb")).unwrap();
        assert!(log.between(start(), start(), 10).unwrap().is_empty());
        assert!(log.between(start() + 1.hour(), start(), 10).unwrap().is_empty());
    }

    #[test]
    fn the_log_survives_reopening_and_old_entries_can_be_pruned() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("actions.redb");
        {
            let log = ActionLog::open(&path).unwrap();
            let mut refused = record("old");
            refused.outcome = Outcome::Refused("needs the Admin role".into());
            log.append(start(), &refused).unwrap();
            log.append(start() + 48.hours(), &record("new")).unwrap();
        }
        let log = ActionLog::open(&path).unwrap();
        assert_eq!(log.prune(start() + 24.hours()).unwrap(), 1);
        assert_eq!(log.prune(start() + 24.hours()).unwrap(), 0);
        assert_eq!(names(&log.between(start(), start() + 72.hours(), 10).unwrap()), ["new"]);
    }
}
