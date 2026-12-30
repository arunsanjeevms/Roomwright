//! Notes about how PCs are used: each PC keeps its own, and the console collects them.

use std::{ops::Range, path::Path, sync::Arc};

use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use rw_proto::{NOTES_AT_ONCE, PublicKey, UsageNote, UsagePage};

use crate::{StoreError, Waiting, waiting};

/// Notes in the order they were made. Numbers are never used again.
const NOTES: TableDefinition<u64, &[u8]> = TableDefinition::new("notes-1");
/// One entry, under zero: which log this is, and the number of the latest note.
const LOG: TableDefinition<u8, (u64, u64)> = TableDefinition::new("log-1");

/// Notes by when they began, the PC they come from, and their number there.
type Place = (i64, [u8; 32], u64);
const COLLECTED: TableDefinition<Place, &[u8]> = TableDefinition::new("collected-1");
/// For each PC the log that the notes are from, and the last one that is here.
const READ: TableDefinition<[u8; 32], (u64, u64)> = TableDefinition::new("read-1");

/// An answer has to fit into one message.
const MOST_BYTES: usize = 512 * 1024;
/// Notes are about a few minutes, so one that began earlier than this before some time
/// ended before it as well.
const LONGEST_NOTE: i64 = 60 * 60 * 1000;

fn failed(error: impl Into<redb::Error>) -> StoreError {
    StoreError::Database(error.into())
}

/// What a PC has noted.
#[derive(Clone)]
pub struct UsageLog {
    db: Arc<Database>,
}

impl UsageLog {
    /// `fresh` names the log if there is none yet.
    pub fn open(path: impl AsRef<Path>, fresh: u64) -> Result<Self, StoreError> {
        let db = Database::create(path).map_err(failed)?;
        let write = db.begin_write().map_err(failed)?;
        write.open_table(NOTES).map_err(failed)?;
        {
            let mut log = write.open_table(LOG).map_err(failed)?;
            if log.get(0).map_err(failed)?.is_none() {
                log.insert(0, (fresh, 0)).map_err(failed)?;
            }
        }
        write.commit().map_err(failed)?;
        Ok(Self { db: Arc::new(db) })
    }

    pub fn add(&self, notes: &[UsageNote]) -> Result<(), StoreError> {
        let write = self.db.begin_write().map_err(failed)?;
        {
            let mut log = write.open_table(LOG).map_err(failed)?;
            let mut table = write.open_table(NOTES).map_err(failed)?;
            let (name, mut last) = log.get(0).map_err(failed)?.map_or((0, 0), |it| it.value());
            for note in notes {
                last += 1;
                let bytes = postcard::to_stdvec(note)?;
                table.insert(last, bytes.as_slice()).map_err(failed)?;
            }
            log.insert(0, (name, last)).map_err(failed)?;
        }
        write.commit().map_err(failed)
    }

    /// The notes after this one, or all of them if it is from another log.
    pub fn after(&self, log: u64, after: u64) -> Result<UsagePage, StoreError> {
        let read = self.db.begin_read().map_err(failed)?;
        let table = read.open_table(LOG).map_err(failed)?;
        let (name, _) = table.get(0).map_err(failed)?.map_or((0, 0), |it| it.value());
        let after = if log == name { after } else { 0 };
        let mut page = UsagePage { log: name, last: after, notes: Vec::new(), has_more: false };
        let mut bytes = 0;
        let table = read.open_table(NOTES).map_err(failed)?;
        for entry in table.range(after.saturating_add(1)..).map_err(failed)? {
            let (number, note) = entry.map_err(failed)?;
            if page.notes.len() == NOTES_AT_ONCE || bytes >= MOST_BYTES {
                page.has_more = true;
                break;
            }
            bytes += note.value().len();
            page.notes.push(postcard::from_bytes(note.value())?);
            page.last = number.value();
        }
        Ok(page)
    }

    pub fn latest(&self) -> Result<Option<UsageNote>, StoreError> {
        let read = self.db.begin_read().map_err(failed)?;
        let table = read.open_table(NOTES).map_err(failed)?;
        let last = table.last().map_err(failed)?;
        last.map(|(_, note)| Ok(postcard::from_bytes(note.value())?)).transpose()
    }

    /// Deletes what ended before this moment, in milliseconds since 1970. The oldest
    /// come first, so it stops at the first one that is newer.
    pub fn delete_before(&self, moment: i64) -> Result<usize, StoreError> {
        self.delete_while(|note| note.ended < moment)
    }

    pub fn delete_all(&self) -> Result<usize, StoreError> {
        self.delete_while(|_| true)
    }

    fn delete_while(&self, is_old: impl Fn(&UsageNote) -> bool) -> Result<usize, StoreError> {
        let write = self.db.begin_write().map_err(failed)?;
        let mut deleted = 0;
        {
            let mut table = write.open_table(NOTES).map_err(failed)?;
            let mut end = None;
            for entry in table.iter().map_err(failed)? {
                let (number, note) = entry.map_err(failed)?;
                // One that can't be read is of no use to anybody.
                let note = postcard::from_bytes::<UsageNote>(note.value());
                if note.is_ok_and(|note| !is_old(&note)) {
                    break;
                }
                end = Some(number.value());
                deleted += 1;
            }
            if let Some(end) = end {
                table.retain_in(..=end, |_, _| false).map_err(failed)?;
            }
        }
        write.commit().map_err(failed)?;
        Ok(deleted)
    }
}

/// A note, and the PC it comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectedNote {
    pub pc: PublicKey,
    pub note: UsageNote,
}

/// Notes of many PCs, for reports. A PC may be off or gone when somebody wants one.
#[derive(Clone)]
pub struct UsageHistory {
    db: Arc<Database>,
}

impl UsageHistory {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let db = Database::create(path).map_err(failed)?;
        let write = db.begin_write().map_err(failed)?;
        write.open_table(COLLECTED).map_err(failed)?;
        write.open_table(READ).map_err(failed)?;
        waiting::prepare(&write)?;
        write.commit().map_err(failed)?;
        Ok(Self { db: Arc::new(db) })
    }

    /// The log of this PC that is known here, and the last note that was read from it.
    /// Both are zero if there is none.
    pub fn read_until(&self, pc: &PublicKey) -> Result<(u64, u64), StoreError> {
        let read = self.db.begin_read().map_err(failed)?;
        let table = read.open_table(READ).map_err(failed)?;
        let until = table.get(pc.0).map_err(failed)?;
        Ok(until.map_or((0, 0), |until| until.value()))
    }

    /// Keeps what a PC has sent. If it's only half done when the power goes, it will be
    /// asked for again.
    pub fn add(&self, pc: &PublicKey, page: &UsagePage) -> Result<(), StoreError> {
        let write = self.db.begin_write().map_err(failed)?;
        let mut new = Vec::new();
        {
            let mut table = write.open_table(COLLECTED).map_err(failed)?;
            let first = page.last.saturating_sub(page.notes.len() as u64);
            for (index, note) in page.notes.iter().enumerate() {
                let bytes = postcard::to_stdvec(note)?;
                // Two logs of the same PC may use the same number at the same time only
                // if its clock was set back.
                let place = (note.began, pc.0, first + index as u64);
                if table.insert(place, bytes.as_slice()).map_err(failed)?.is_none() {
                    new.push(place);
                }
            }
            let mut read = write.open_table(READ).map_err(failed)?;
            read.insert(pc.0, (page.log, page.last)).map_err(failed)?;
        }
        waiting::put(&write, new)?;
        write.commit().map_err(failed)
    }

    /// Hands over every note that has to do with this time, the oldest first.
    pub fn each(
        &self,
        time: Range<i64>,
        mut take: impl FnMut(CollectedNote),
    ) -> Result<(), StoreError> {
        let read = self.db.begin_read().map_err(failed)?;
        let table = read.open_table(COLLECTED).map_err(failed)?;
        if time.is_empty() {
            return Ok(());
        }
        let first = (time.start.saturating_sub(LONGEST_NOTE), [0; 32], 0);
        for entry in table.range(first..(time.end, [0; 32], 0)).map_err(failed)? {
            let (place, note) = entry.map_err(failed)?;
            let note: UsageNote = postcard::from_bytes(note.value())?;
            if note.ended >= time.start {
                take(CollectedNote { pc: PublicKey(place.value().1), note });
            }
        }
        Ok(())
    }

    /// Whether notes have to wait here until they have gone to the history that several
    /// consoles share. When it is switched on, all that are here do.
    pub fn share(&self, is_on: bool) -> Result<(), StoreError> {
        waiting::switch(&self.db, is_on, |write| {
            let table = write.open_table(COLLECTED).map_err(failed)?;
            let places = table.iter().map_err(failed)?;
            places.map(|entry| Ok(entry.map_err(failed)?.0.value())).collect()
        })
    }

    /// The first few notes that wait, each with its number on its PC.
    pub fn to_share(
        &self,
        most: usize,
    ) -> Result<Option<Waiting<(u64, CollectedNote)>>, StoreError> {
        let read = self.db.begin_read().map_err(failed)?;
        let table = read.open_table(COLLECTED).map_err(failed)?;
        waiting::first(&read, most, |place: Place| {
            let Some(note) = table.get(place).map_err(failed)? else { return Ok(None) };
            // One that can't be read would keep all others from going.
            let note = postcard::from_bytes(note.value()).ok();
            Ok(note.map(|note| (place.2, CollectedNote { pc: PublicKey(place.1), note })))
        })
    }

    pub fn shared(&self, until: u64) -> Result<(), StoreError> {
        waiting::done(&self.db, until)
    }

    /// How many notes wait.
    pub fn count_to_share(&self) -> Result<u64, StoreError> {
        waiting::count(&self.db)
    }

    /// When the oldest note began, in milliseconds since 1970.
    pub fn oldest(&self) -> Result<Option<i64>, StoreError> {
        let read = self.db.begin_read().map_err(failed)?;
        let table = read.open_table(COLLECTED).map_err(failed)?;
        let first = table.first().map_err(failed)?;
        Ok(first.map(|(place, _)| place.value().0))
    }

    /// Deletes everything, but still knows what has been read.
    pub fn delete_all(&self) -> Result<usize, StoreError> {
        self.delete_before(i64::MAX)
    }

    /// Deletes what began before this moment.
    pub fn delete_before(&self, moment: i64) -> Result<usize, StoreError> {
        let write = self.db.begin_write().map_err(failed)?;
        let mut deleted = 0;
        {
            let mut table = write.open_table(COLLECTED).map_err(failed)?;
            table
                .retain_in(..(moment, [0; 32], 0), |_, _| {
                    deleted += 1;
                    false
                })
                .map_err(failed)?;
        }
        write.commit().map_err(failed)?;
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests {
    use rw_proto::Used;

    use super::*;

    const HOUR: i64 = 60 * 60 * 1000;

    fn note(user: &str, began: i64) -> UsageNote {
        let used = Used::Pc { arrived: false, active: 1 };
        UsageNote { user: user.into(), began, ended: began + 300_000, used }
    }

    fn users(notes: &[UsageNote]) -> Vec<&str> {
        notes.iter().map(|note| note.user.as_str()).collect()
    }

    #[test]
    fn a_console_only_asks_for_what_it_doesnt_have() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("usage.redb");
        let log = UsageLog::open(&path, 7).unwrap();
        assert_eq!(log.latest().unwrap(), None);
        log.add(&[note("amira", 0), note("ben", 1)]).unwrap();
        assert_eq!(log.latest().unwrap(), Some(note("ben", 1)));
        let first = log.after(0, 0).unwrap();
        assert_eq!((first.log, first.last, first.has_more), (7, 2, false));
        assert_eq!(users(&first.notes), ["amira", "ben"]);
        assert!(log.after(7, 2).unwrap().notes.is_empty());
        log.add(&[note("chloe", 2)]).unwrap();
        assert_eq!(users(&log.after(7, 2).unwrap().notes), ["chloe"]);
        // Numbers go on after everything has been deleted, and after opening it again.
        assert_eq!(log.delete_all().unwrap(), 3);
        drop(log);
        let log = UsageLog::open(&path, 8).unwrap();
        log.add(&[note("dev", 3)]).unwrap();
        let page = log.after(7, 3).unwrap();
        assert_eq!((page.log, page.last, users(&page.notes)), (7, 4, vec!["dev"]));
        // Somebody who knows another log gets everything.
        assert_eq!(users(&log.after(9, 100).unwrap().notes), ["dev"]);
    }

    #[test]
    fn a_long_log_comes_in_pages() {
        let folder = tempfile::tempdir().unwrap();
        let log = UsageLog::open(folder.path().join("usage.redb"), 7).unwrap();
        let many: Vec<_> = (0..NOTES_AT_ONCE as i64 + 5).map(|at| note("amira", at)).collect();
        log.add(&many).unwrap();
        let first = log.after(7, 0).unwrap();
        assert_eq!((first.notes.len(), first.has_more), (NOTES_AT_ONCE, true));
        let rest = log.after(7, first.last).unwrap();
        assert_eq!((rest.notes.len(), rest.has_more), (5, false));
        // Long titles fill a message sooner.
        let long: Vec<_> = (0..700).map(|at| note(&"x".repeat(1000), at)).collect();
        log.add(&long).unwrap();
        let page = log.after(7, rest.last).unwrap();
        assert!(page.has_more && page.notes.len() < 700);
        assert!(rw_proto::encode(&page).unwrap().len() < 1024 * 1024);
    }

    #[test]
    fn old_notes_go_away_on_the_pc() {
        let folder = tempfile::tempdir().unwrap();
        let log = UsageLog::open(folder.path().join("usage.redb"), 7).unwrap();
        log.add(&[note("amira", 0), note("ben", HOUR), note("chloe", 2 * HOUR)]).unwrap();
        assert_eq!(log.delete_before(HOUR).unwrap(), 1);
        assert_eq!(users(&log.after(0, 0).unwrap().notes), ["ben", "chloe"]);
        assert_eq!(log.delete_before(HOUR).unwrap(), 0);
    }

    #[test]
    fn notes_of_many_pcs_come_back_by_time() {
        let folder = tempfile::tempdir().unwrap();
        let history = UsageHistory::open(folder.path().join("history.redb")).unwrap();
        let (one, other) = (PublicKey([1; 32]), PublicKey([2; 32]));
        assert_eq!(history.read_until(&one).unwrap(), (0, 0));
        assert_eq!(history.oldest().unwrap(), None);
        let page = |last, notes: Vec<UsageNote>| UsagePage { log: 7, last, notes, has_more: false };
        history.add(&one, &page(2, vec![note("amira", HOUR), note("amira", 3 * HOUR)])).unwrap();
        history.add(&other, &page(9, vec![note("ben", 2 * HOUR)])).unwrap();
        // The same page once more changes nothing.
        history.add(&other, &page(9, vec![note("ben", 2 * HOUR)])).unwrap();
        assert_eq!(history.read_until(&other).unwrap(), (7, 9));
        let seen = |time: Range<i64>| {
            let mut seen = Vec::new();
            history.each(time, |it| seen.push((it.pc.0[0], it.note.user))).unwrap();
            seen
        };
        let (amira, ben) = ((1, "amira".to_owned()), (2, "ben".to_owned()));
        assert_eq!(seen(0..4 * HOUR), [amira.clone(), ben.clone(), amira.clone()]);
        // One that has begun before counts as well if it goes on.
        assert_eq!(seen(HOUR + 1000..3 * HOUR), [amira.clone(), ben.clone()]);
        assert!(seen(HOUR..HOUR).is_empty());
        assert_eq!(history.oldest().unwrap(), Some(HOUR));
        assert_eq!(history.delete_before(2 * HOUR + 1).unwrap(), 2);
        assert_eq!(seen(0..4 * HOUR), [amira]);
        assert_eq!((history.delete_all().unwrap(), history.oldest().unwrap()), (1, None));
        // What was deleted here isn't fetched again.
        assert_eq!(history.read_until(&one).unwrap(), (7, 2));
    }

    #[test]
    fn notes_wait_until_they_are_shared() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.redb");
        let pc = PublicKey([1; 32]);
        let page = |last, notes: Vec<UsageNote>| UsagePage { log: 7, last, notes, has_more: false };
        let waiting = |history: &UsageHistory, most: usize| {
            let waiting = history.to_share(most).unwrap()?;
            let names = waiting.entries.into_iter().map(|(number, it)| (number, it.note.user));
            Some((waiting.until, names.collect::<Vec<_>>()))
        };
        let named = |number: u64, name: &str| (number, name.to_owned());
        {
            let history = UsageHistory::open(&path).unwrap();
            history.add(&pc, &page(2, vec![note("amira", 0), note("ben", HOUR)])).unwrap();
            assert_eq!(waiting(&history, 9), None);
            history.share(true).unwrap();
            history.share(true).unwrap();
            // One of them comes a second time.
            history.add(&pc, &page(3, vec![note("ben", HOUR), note("chloe", HOUR)])).unwrap();
            assert_eq!(waiting(&history, 2), Some((1, vec![named(0, "amira"), named(1, "ben")])));
        }
        let history = UsageHistory::open(&path).unwrap();
        history.shared(1).unwrap();
        assert_eq!(waiting(&history, 9), Some((2, vec![named(2, "chloe")])));
        // What was deleted needn't go anywhere, but its place still has to be cleared.
        history.delete_all().unwrap();
        assert_eq!(waiting(&history, 9), Some((2, vec![])));
        assert_eq!(history.count_to_share().unwrap(), 1);
        history.share(false).unwrap();
        history.add(&pc, &page(4, vec![note("dev", HOUR)])).unwrap();
        assert_eq!(waiting(&history, 9), None);
        // Numbers go on, so that a late answer can't be about these.
        history.share(true).unwrap();
        assert_eq!(waiting(&history, 9), Some((3, vec![named(3, "dev")])));
    }
}
