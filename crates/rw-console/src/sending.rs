//! Sends finished recordings to a storage outside the room, which belongs to the school.
//!
//! One recording goes after the other. Whatever can't be sent is tried again later, also
//! after a restart, and until then nothing deletes it because of its age.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use jiff::Timestamp;
use rw_cloud::{
    KeptSecret, Parcel, Secret, SendError, Storage, StorageSettings, WebError, open_storage,
};
use rw_store::{RecordedAs, RecordingEntry, RecordingIndex, SentBook, SentMark, StoreError};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, mpsc, oneshot};

use crate::{
    ConsoleEvent, ConsoleHandle,
    console::{Shared, lock},
};

/// How long to wait after something went wrong. The last one goes for all that follow.
const PAUSES: [Duration; 5] = [
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(2 * 60),
    Duration::from_secs(10 * 60),
    Duration::from_secs(30 * 60),
];
/// How often to look for work without being told.
const LOOK: Duration = Duration::from_secs(5);
/// How many pictures are sent at once. A break then doesn't cost all of them.
const PICTURES: usize = 50;

fn pause_after(failures: u32) -> Duration {
    PAUSES[(failures.max(1) as usize - 1).min(PAUSES.len() - 1)]
}

/// Where recordings are sent, and which. Nothing is while the storage has no kind.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SendingSettings {
    /// Whatever has been recorded since then is sent by itself. `None` if only those are
    /// that somebody chooses.
    pub since: Option<Timestamp>,
    pub storage: StorageSettings,
}

impl SendingSettings {
    pub fn is_on(&self) -> bool {
        self.storage.kind.is_some()
    }
}

/// How things stand between a recording and the storage.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SendState {
    /// Nobody wants it there.
    #[default]
    Here,
    Waiting,
    Going {
        /// In bytes. Some ways of sending only tell when everything is there.
        sent: u64,
        of: u64,
    },
    Sent {
        at: Timestamp,
        place: String,
    },
}

/// How things stand altogether.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sending {
    pub is_on: bool,
    /// Those that aren't there yet, by their numbers.
    pub states: HashMap<u64, SendState>,
    /// Why nothing gets there right now.
    pub problem: Option<String>,
    /// When it is tried again.
    pub again: Option<Timestamp>,
}

impl Sending {
    /// How many recordings aren't there yet.
    pub fn waiting(&self) -> usize {
        let is_waiting =
            |state: &&SendState| matches!(state, SendState::Waiting | SendState::Going { .. });
        self.states.values().filter(is_waiting).count()
    }
}

/// What is on its way right now.
struct Current {
    id: u64,
    of: u64,
    sent: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}

impl Current {
    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Desk {
    settings: SendingSettings,
    secret: KeptSecret,
    storage: Option<Arc<dyn Storage>>,
    problem: Option<String>,
    /// Nothing is sent before.
    pause: Option<Instant>,
    /// How often in a row the place was the problem.
    failures: u32,
    /// How often each recording didn't get there, and when it may go again.
    tries: HashMap<u64, (u32, Instant)>,
    /// How many pictures of a recording are there already.
    pictures: HashMap<u64, usize>,
    current: Option<Current>,
}

impl Desk {
    /// Whether a recording that is finished has to be there and isn't.
    fn is_wanted(&self, entry: &RecordingEntry, mark: Option<&SentMark>) -> bool {
        match mark {
            Some(SentMark::Wanted) => true,
            Some(_) => false,
            None => self.settings.since.is_some_and(|since| entry.began >= since.as_millisecond()),
        }
    }

    fn start_over(&mut self) {
        (self.pause, self.failures, self.problem) = (None, 0, None);
        self.tries.clear();
        if let Some(current) = &self.current {
            current.stop();
        }
    }
}

pub(crate) struct SendingDesk {
    book: SentBook,
    index: RecordingIndex,
    desk: Mutex<Desk>,
    /// Says that there may be something to do.
    look: Arc<Notify>,
    /// Hands passwords to OpenSSH.
    asker: PathBuf,
}

impl SendingDesk {
    pub(crate) fn open(
        path: &Path,
        index: RecordingIndex,
        settings: SendingSettings,
        asker: PathBuf,
    ) -> Result<Self, StoreError> {
        let desk = Desk { settings, ..Desk::default() };
        let look = Arc::default();
        Ok(Self { book: SentBook::open(path)?, index, desk: Mutex::new(desk), look, asker })
    }

    pub(crate) fn close(&self) {
        lock(&self.desk).start_over();
    }

    /// Whether somebody still waits for this recording to be sent.
    pub(crate) fn needs(&self, id: u64, entry: &RecordingEntry) -> bool {
        let desk = lock(&self.desk);
        desk.settings.is_on() && desk.is_wanted(entry, self.book.marks().get(&id))
    }

    /// A recording has been deleted here.
    pub(crate) fn forget(&self, id: u64) {
        let mut desk = lock(&self.desk);
        if let Some(current) = desk.current.as_ref().filter(|current| current.id == id) {
            current.stop();
        }
        desk.tries.remove(&id);
        desk.pictures.remove(&id);
        if let Err(error) = self.book.forget(id) {
            tracing::warn!(%error, "a recording is still on the list of those that were sent");
        }
    }

    /// Nobody waits any more for those that were chosen. What was sent stays known.
    fn forget_wishes(&self) {
        let marks = self.book.marks();
        let wished = marks.iter().filter(|(_, mark)| **mark == SentMark::Wanted);
        let wished: Vec<u64> = wished.map(|(id, _)| *id).collect();
        drop(marks);
        wished.into_iter().for_each(|id| self.forget(id));
    }

    fn mark(&self, id: u64, mark: SentMark) {
        if let Err(error) = self.book.mark(id, mark) {
            tracing::error!(%error, "it can't be noted that a recording was sent");
        }
    }

    /// Everything that has to be sent, in the order in which it should go.
    fn waiting(&self, desk: &Desk, running: impl Fn(u64) -> bool) -> Vec<(u64, RecordingEntry)> {
        if !desk.settings.is_on() {
            return Vec::new();
        }
        let all = self.index.all().unwrap_or_else(|error| {
            tracing::error!(%error, "the list of recordings can't be read");
            Vec::new()
        });
        let marks = self.book.marks();
        let is_wanted = |(id, entry): &(u64, RecordingEntry)| {
            entry.length.is_some() && !running(*id) && desk.is_wanted(entry, marks.get(id))
        };
        let mut waiting: Vec<_> = all.into_iter().filter(is_wanted).collect();
        // One that never gets through doesn't keep the others from it.
        let tries = |id| desk.tries.get(&id).map_or(0, |(count, _)| *count);
        waiting.sort_by_key(|(id, entry)| (tries(*id), entry.began, *id));
        waiting
    }

    /// Opens the storage if that hasn't happened yet with these settings.
    fn storage(&self, desk: &mut Desk) -> Option<Arc<dyn Storage>> {
        if desk.storage.is_none() {
            let settings = &desk.settings.storage;
            let secret = desk.secret.for_purpose(&settings.purpose());
            match open_storage(settings, &secret, &self.asker) {
                Ok(storage) => desk.storage = Some(storage),
                Err(problem) => {
                    desk.problem = Some(problem.to_string());
                    return None;
                }
            }
        }
        desk.storage.clone()
    }
}

/// One recording on its way, or some of its pictures.
struct Job {
    id: u64,
    storage: Arc<dyn Storage>,
    parcels: Vec<Parcel>,
    /// How many pictures are there once this has arrived. `None` if that is all.
    pictures: Option<usize>,
    /// Bytes that went before.
    before: u64,
    sent: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}

impl Job {
    /// Works on a thread that nobody has to wait for when the console closes.
    async fn run(&self) -> Result<(), SendError> {
        let (tell, told) = oneshot::channel();
        let (storage, parcels) = (Arc::clone(&self.storage), self.parcels.clone());
        let (sent, stop, before) = (Arc::clone(&self.sent), Arc::clone(&self.stop), self.before);
        let watch = move |bytes: u64| {
            sent.fetch_max(before + bytes, Ordering::Relaxed);
            !stop.load(Ordering::Relaxed)
        };
        let started = thread::Builder::new().name("rw-send".into()).spawn(move || {
            let _ = tell.send(storage.send_all(&parcels, &watch));
        });
        started.map_err(SendError::File)?;
        told.await.unwrap_or_else(|_| Err(WebError::Stopped.into()))
    }
}

/// The folder for the day and the name of the file, as they are here.
fn place_for(folders: &[String], path: &Path) -> Vec<String> {
    let name = |path: &Path| path.file_name().map(|name| name.to_string_lossy().into_owned());
    let own = [path.parent().and_then(name), name(path)];
    folders.iter().cloned().chain(own.into_iter().flatten()).collect()
}

impl Shared {
    /// Sends recordings until the console closes. `ended` tells the number of each one
    /// that nobody writes any more.
    pub(crate) fn keep_sending(self: &Arc<Self>, mut ended: mpsc::UnboundedReceiver<u64>) {
        let weak = Arc::downgrade(self);
        self.runtime.spawn(async move {
            while let Some(id) = ended.recv().await {
                let Some(shared) = weak.upgrade() else { return };
                shared.recording_ended(id);
            }
        });
        let weak = Arc::downgrade(self);
        let look = Arc::clone(&self.sending.look);
        self.runtime.spawn(async move {
            loop {
                let job = {
                    let Some(shared) = weak.upgrade() else { return };
                    if shared.is_closing() {
                        return;
                    }
                    shared.next_to_send()
                };
                let Some(job) = job else {
                    // Whichever comes first. Nothing is lost if both come.
                    let _ = tokio::time::timeout(LOOK, look.notified()).await;
                    continue;
                };
                let result = job.run().await;
                let Some(shared) = weak.upgrade() else { return };
                shared.was_sent(&job, result);
            }
        });
    }

    fn recording_ended(&self, id: u64) {
        let entry = self.recordings.index().get(id).ok().flatten();
        if let Some(entry) = entry.filter(|entry| entry.length.is_some()) {
            self.feed.recording_finished(&entry);
            self.sending.look.notify_one();
        }
    }

    fn next_to_send(&self) -> Option<Job> {
        let sending = &self.sending;
        let mut desk = lock(&sending.desk);
        let now = Instant::now();
        if self.is_closing() || desk.pause.is_some_and(|pause| now < pause) {
            return None;
        }
        let waiting = sending.waiting(&desk, |id| self.recordings.is_running(id));
        let may_go = |id| desk.tries.get(&id).is_none_or(|(_, again)| now >= *again);
        let (id, entry) = waiting.into_iter().find(|(id, _)| may_go(*id))?;
        let had_problem = desk.problem.is_some();
        let Some(storage) = sending.storage(&mut desk) else {
            // Only new settings change anything.
            desk.pause = Some(now + pause_after(PAUSES.len() as u32));
            if !had_problem {
                self.emit(ConsoleEvent::SendingChanged);
            }
            return None;
        };
        let folders = desk.settings.storage.folders().unwrap_or_default();
        let to = place_for(&folders, &entry.path);
        let size = |path: &Path| fs::metadata(path).map_or(0, |file| file.len());
        let (parcels, pictures, before, of) = match entry.what {
            RecordedAs::Film | RecordedAs::Voices => {
                let of = size(&entry.path);
                (vec![Parcel { from: entry.path, to }], None, 0, of)
            }
            RecordedAs::Pictures => {
                let names = picture_names(&entry.path);
                let done = desk.pictures.get(&id).copied().unwrap_or(0).min(names.len());
                let end = (done + PICTURES).min(names.len());
                let parcel = |name: &String| Parcel {
                    from: entry.path.join(name),
                    to: to.iter().chain([name]).cloned().collect(),
                };
                let before = names[..done].iter().map(|name| size(&entry.path.join(name))).sum();
                let parcels = match end {
                    // Without any picture, the folder itself is what's missing.
                    0 => vec![Parcel { from: entry.path.join("1"), to }],
                    _ => names[done..end].iter().map(parcel).collect(),
                };
                (parcels, (end < names.len()).then_some(end), before, entry.bytes)
            }
        };
        let (sent, stop) = (Arc::new(AtomicU64::new(before)), Arc::<AtomicBool>::default());
        let is_news = desk.current.as_ref().is_none_or(|current| current.id != id);
        desk.current = Some(Current { id, of, sent: Arc::clone(&sent), stop: Arc::clone(&stop) });
        drop(desk);
        if is_news {
            self.emit(ConsoleEvent::SendingChanged);
        }
        Some(Job { id, storage, parcels, pictures, before, sent, stop })
    }

    fn was_sent(&self, job: &Job, result: Result<(), SendError>) {
        let id = job.id;
        let entry = self.recordings.index().get(id).ok().flatten();
        let mut desk = lock(&self.sending.desk);
        if job.stop.load(Ordering::Relaxed) {
            // Something else is wanted now, so this says nothing any more.
            desk.current = None;
            return;
        }
        let error = match result {
            Ok(()) => {
                (desk.failures, desk.pause, desk.problem) = (0, None, None);
                if let Some(done) = job.pictures {
                    desk.pictures.insert(id, done);
                    return;
                }
                desk.current = None;
                desk.tries.remove(&id);
                desk.pictures.remove(&id);
                let place = desk.settings.storage.place();
                let at = Timestamp::now().as_millisecond();
                self.sending.mark(id, SentMark::Sent { at, place });
                drop(desk);
                if let Some(entry) = entry {
                    self.note_recording("look.record.send", &entry, &Ok::<_, SendError>(()));
                    self.feed.recording_sent(&entry);
                }
                self.emit(ConsoleEvent::SendingChanged);
                return;
            }
            Err(error) => error,
        };
        desk.current = None;
        let is_missing =
            matches!(&error, SendError::File(error) if error.kind() == io::ErrorKind::NotFound);
        let folder = entry.as_ref().and_then(|entry| entry.path.parent()?.parent());
        if is_missing && folder.is_some_and(Path::exists) {
            // Somebody has deleted or moved it, and it won't come back by itself.
            self.sending.mark(id, SentMark::Gone);
        } else {
            tracing::warn!(%error, "a recording could not be sent");
            let count = desk.tries.get(&id).map_or(0, |(count, _)| *count) + 1;
            let now = Instant::now();
            desk.tries.insert(id, (count, now + pause_after(count)));
            desk.problem = Some(error.to_string());
            if !error.is_about_the_file() {
                desk.failures += 1;
                desk.pause = Some(now + pause_after(desk.failures));
            }
        }
        drop(desk);
        self.emit(ConsoleEvent::SendingChanged);
    }
}

fn picture_names(folder: &Path) -> Vec<String> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let names = files.map(|file| file.file_name().to_string_lossy().into_owned());
    let mut names: Vec<_> = names.filter(|name| rw_record::is_picture_name(name)).collect();
    names.sort_unstable();
    names
}

impl ConsoleHandle {
    /// Changes where recordings are sent. Without a new secret, the old one stays if it is
    /// still for the same account on the same server. Returns what has to be kept.
    pub fn set_sending(
        &self,
        settings: SendingSettings,
        secret: Option<Secret>,
    ) -> Result<KeptSecret, StoreError> {
        self.shared.change(|all| all.sending = settings.clone())?;
        if !settings.is_on() {
            self.shared.sending.forget_wishes();
        }
        let kept = {
            let mut desk = lock(&self.shared.sending.desk);
            let purpose = settings.storage.purpose();
            let secret = secret.unwrap_or_else(|| desk.secret.for_purpose(&purpose));
            desk.start_over();
            desk.secret = KeptSecret { purpose, secret };
            if desk.settings.storage != settings.storage {
                desk.pictures.clear();
            }
            desk.settings = settings;
            desk.storage = None;
            desk.secret.clone()
        };
        self.shared.sending.look.notify_one();
        self.shared.emit(ConsoleEvent::SendingChanged);
        Ok(kept)
    }

    /// Hands over the secret that was kept since the last time.
    pub fn set_sending_secret(&self, secret: KeptSecret) {
        let mut desk = lock(&self.shared.sending.desk);
        desk.secret = secret;
        desk.start_over();
        desk.storage = None;
        self.shared.sending.look.notify_one();
    }

    /// Whether there is a secret for this account on this server.
    pub fn has_sending_secret(&self, storage: &StorageSettings) -> bool {
        let desk = lock(&self.shared.sending.desk);
        !desk.secret.for_purpose(&storage.purpose()).is_empty()
    }

    /// Tells what is wrong with these settings, as far as this PC can know it.
    pub fn check_storage(
        &self,
        storage: &StorageSettings,
        secret: Option<&Secret>,
    ) -> Result<(), String> {
        let kept = lock(&self.shared.sending.desk).secret.for_purpose(&storage.purpose());
        let secret = secret.unwrap_or(&kept);
        let opened = open_storage(storage, secret, &self.shared.sending.asker);
        opened.map(drop).map_err(|problem| problem.to_string())
    }

    /// Sends a small file to see whether the settings are right.
    pub fn try_storage(
        &self,
        storage: &StorageSettings,
        secret: Option<Secret>,
    ) -> impl Future<Output = Result<(), String>> + Send + use<> {
        let kept = lock(&self.shared.sending.desk).secret.for_purpose(&storage.purpose());
        let opened = open_storage(storage, &secret.unwrap_or(kept), &self.shared.sending.asker)
            .map_err(|problem| problem.to_string());
        let folders = storage.folders().unwrap_or_default();
        async move {
            let storage = opened?;
            let (tell, told) = oneshot::channel();
            thread::spawn(move || {
                let _ = tell.send(storage.try_out(&folders).map_err(|error| error.to_string()));
            });
            told.await.unwrap_or_else(|_| Err("it was interrupted".to_owned()))
        }
    }

    /// Sends these recordings too, whenever they were made. If something went wrong
    /// before, it is tried again right away.
    pub fn send_recordings(&self, ids: &[u64]) -> Result<(), StoreError> {
        let here = lock(&self.shared.sending.desk).settings.storage.place();
        for id in ids {
            // What another storage has, this one may want as well.
            let is_there = matches!(
                self.shared.sending.book.marks().get(id),
                Some(SentMark::Sent { place, .. }) if *place == here
            );
            if !is_there {
                self.shared.sending.book.mark(*id, SentMark::Wanted)?;
            }
        }
        self.send_again();
        self.shared.emit(ConsoleEvent::SendingChanged);
        Ok(())
    }

    /// Doesn't wait any longer after something went wrong.
    pub fn send_again(&self) {
        let mut desk = lock(&self.shared.sending.desk);
        if desk.current.is_none() {
            desk.start_over();
        }
        drop(desk);
        self.shared.sending.look.notify_one();
    }

    /// How things stand with the storage outside the room.
    pub fn sending(&self) -> Sending {
        let sending = &self.shared.sending;
        let desk = lock(&sending.desk);
        let mut states: HashMap<_, _> = sending
            .waiting(&desk, |id| self.shared.recordings.is_running(id))
            .into_iter()
            .map(|(id, _)| (id, SendState::Waiting))
            .collect();
        for (id, mark) in &*sending.book.marks() {
            if let SentMark::Sent { at, place } = mark {
                let at = Timestamp::from_millisecond(*at).unwrap_or_default();
                states.insert(*id, SendState::Sent { at, place: place.clone() });
            }
        }
        // One that was stopped is only about to notice.
        let current = desk.current.as_ref().filter(|it| !it.stop.load(Ordering::Relaxed));
        if let Some(Current { id, of, sent, .. }) = current {
            let sent = sent.load(Ordering::Relaxed).min(*of);
            states.insert(*id, SendState::Going { sent, of: *of });
        }
        let left = desk.pause.map(|pause| pause.saturating_duration_since(Instant::now()));
        let again = left.filter(|left| !left.is_zero());
        Sending {
            is_on: desk.settings.is_on(),
            states,
            problem: desk.problem.clone(),
            again: again.and_then(|left| Timestamp::now().checked_add(left).ok()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_keep_the_folder_of_their_day() {
        let folders = ["Roomwright".to_owned(), "Room 12".to_owned()];
        let path = Path::new(r"C:\Videos\2026-12-30\Léa 10.15.03.mp4");
        let place = ["Roomwright", "Room 12", "2026-12-30", "Léa 10.15.03.mp4"];
        assert_eq!(place_for(&folders, path), place);
        assert_eq!(place_for(&[], Path::new("a.mp4")), ["a.mp4"]);
    }

    #[test]
    fn waiting_gets_longer_and_longer() {
        assert_eq!(
            [0, 1, 2, 5, 99].map(pause_after),
            [5, 5, 30, 1800, 1800].map(Duration::from_secs)
        );
    }
}
