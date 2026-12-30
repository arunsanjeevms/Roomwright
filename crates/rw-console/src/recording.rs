//! Records what is on the students' screens: by hand, at certain times or always.
//!
//! The student PCs see to the banner that tells their users. Here it is decided who is
//! recorded, and the files are looked after.

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use jiff::{Timestamp, ToSpan, tz::TimeZone};
use rw_policy::schedule::{MinuteOfDay, Weekday, WeeklySchedule};
use rw_proto::{
    Codec, Command, LookCommand, MediaPacket, MonitorChoice, PublicKey, RecordOptions, StreamId,
};
use rw_record::{Film, FilmError, FilmFile, RecordingKey, Sound};
use rw_store::{ActionRecord, Outcome, RecordedAs, RecordingEntry, RecordingIndex, StoreError};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{self, UnboundedReceiver};

use crate::{
    ConsoleEvent, ConsoleHandle, KnownPc, RequestError,
    console::{Shared, lock},
    recorder::{Job, Order, Recorder, UnderWay},
    recording_copy::{save_as_mp4, save_as_wav},
};

/// The stream that is recorded. It is neither one the teacher looks at nor one for the
/// class.
pub(crate) const RECORDING: StreamId = StreamId(999);
/// How often schedules are looked at.
const TEND: Duration = Duration::from_secs(2);
/// How often old recordings are deleted.
const CLEAN: Duration = Duration::from_secs(60 * 60);

/// Says how many bytes are left where a folder is. `None` if it can't be told.
pub type Room = Arc<dyn Fn(&Path) -> Option<u64> + Send + Sync>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordingFormat {
    /// Every PC and phone can play it.
    #[default]
    Mp4,
    Mkv,
    /// A folder of numbered JPEG pictures.
    Pictures,
}

/// How large the picture is at most.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordingSize {
    /// As it is on the screen.
    Full,
    Large,
    /// Text can still be read.
    #[default]
    Medium,
    Small,
}

impl RecordingSize {
    /// Width and height that the picture has to fit into.
    pub fn limits(self) -> (u16, u16) {
        match self {
            Self::Full => (7680, 4320),
            Self::Large => (1920, 1200),
            Self::Medium => (1280, 800),
            Self::Small => (960, 600),
        }
    }
}

/// When screens are recorded without anybody asking for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordWhen {
    #[default]
    ByHand,
    /// At certain times of the week.
    Times,
    /// For as long as a PC is connected.
    Always,
}

/// Whose screens are recorded without anybody asking for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordWhom {
    #[default]
    Everyone,
    /// This group and those inside it.
    Group(Vec<String>),
    Pcs(Vec<PublicKey>),
}

impl RecordWhom {
    pub fn includes(&self, pc: &KnownPc) -> bool {
        match self {
            Self::Everyone => true,
            Self::Group(group) => !group.is_empty() && pc.group.starts_with(group),
            Self::Pcs(pcs) => pcs.contains(&pc.key),
        }
    }
}

/// How this teacher records.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordingSettings {
    /// `None` means the usual one. A folder in the network works as well.
    pub folder: Option<PathBuf>,
    pub format: RecordingFormat,
    /// The shortest time from one picture to the next.
    pub interval_ms: u32,
    pub size: RecordingSize,
    /// From 1 to 100.
    pub quality: u8,
    pub all_monitors: bool,
    /// A new file begins when one has this many megabytes.
    pub split_megabytes: Option<u32>,
    /// Older recordings are deleted.
    pub keep_days: Option<u32>,
    pub encrypt: bool,
    pub when: RecordWhen,
    pub times: WeeklySchedule,
    pub whom: RecordWhom,
}

impl Default for RecordingSettings {
    fn default() -> Self {
        Self {
            folder: None,
            format: RecordingFormat::default(),
            interval_ms: 1000,
            size: RecordingSize::default(),
            quality: 60,
            all_monitors: false,
            split_megabytes: None,
            keep_days: None,
            encrypt: false,
            when: RecordWhen::default(),
            times: WeeklySchedule::default(),
            whom: RecordWhom::default(),
        }
    }
}

impl RecordingSettings {
    /// Whether this PC is to be recorded right now without anybody asking for it.
    pub fn is_due(&self, pc: &KnownPc, day: Weekday, minute: MinuteOfDay) -> bool {
        let is_time = match self.when {
            RecordWhen::ByHand => false,
            RecordWhen::Times => self.times.is_active(day, minute),
            RecordWhen::Always => true,
        };
        is_time && self.whom.includes(pc)
    }

    fn options(&self) -> RecordOptions {
        let (max_width, max_height) = self.size.limits();
        RecordOptions {
            stream: RECORDING,
            monitor: if self.all_monitors { MonitorChoice::All } else { MonitorChoice::Primary },
            interval_ms: self.interval_ms,
            max_width,
            max_height,
            quality: self.quality.clamp(1, 100),
            codec: if self.format == RecordingFormat::Pictures { Codec::Jpeg } else { Codec::H264 },
        }
    }

    /// What a recording under way depends on. If any of it changes, a new file begins.
    fn way(&self) -> Self {
        Self {
            keep_days: None,
            when: RecordWhen::default(),
            times: WeeklySchedule::default(),
            whom: RecordWhom::default(),
            ..self.clone()
        }
    }
}

/// How things stand with a screen that is being recorded, or will be as soon as somebody
/// signs in there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordingNow {
    /// When the current file began. `None` while nothing is written.
    pub since: Option<Timestamp>,
    pub bytes: u64,
    /// Why nothing is written.
    pub problem: Option<String>,
    /// The teacher started it, not a schedule.
    pub by_hand: bool,
}

/// A recording that was made here, and its number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recorded {
    pub id: u64,
    pub entry: RecordingEntry,
    /// Somebody is still writing it.
    pub is_running: bool,
}

struct Running {
    recorder: Recorder,
    /// Whose screen it is. Nobody's film goes on with somebody else.
    user: String,
    way: RecordingSettings,
    /// Which keys there were, as a number that goes up with every change.
    keys: u64,
    /// The connection over which the pictures were asked for.
    asked: Option<u64>,
}

#[derive(Default)]
struct Tapes {
    by_hand: HashSet<PublicKey>,
    /// Stopped by hand, although it is their time. That holds until their time is over.
    stopped: HashSet<PublicKey>,
    running: HashMap<PublicKey, Running>,
    keys: u64,
}

#[derive(Default)]
struct Keys {
    /// Encrypts new recordings.
    current: Option<RecordingKey>,
    /// They only open recordings from before.
    older: Vec<RecordingKey>,
}

impl Keys {
    fn all(&self) -> Vec<RecordingKey> {
        self.current.iter().chain(&self.older).cloned().collect()
    }
}

/// Everything about recording that the whole console shares.
pub(crate) struct Recordings {
    tapes: Mutex<Tapes>,
    index: RecordingIndex,
    under_way: UnderWay,
    /// Tells which recordings have ended. Whoever sends them takes it.
    ended: Mutex<Option<UnboundedReceiver<u64>>>,
    keys: Mutex<Keys>,
    usual_folder: PathBuf,
    room: Room,
    zone: TimeZone,
}

impl Recordings {
    pub(crate) fn open(
        index: PathBuf,
        usual_folder: PathBuf,
        room: Room,
        zone: TimeZone,
    ) -> Result<Self, StoreError> {
        let (ended, told) = mpsc::unbounded_channel();
        Ok(Self {
            tapes: Mutex::default(),
            index: RecordingIndex::open(index)?,
            under_way: UnderWay::telling(ended),
            ended: Mutex::new(Some(told)),
            keys: Mutex::default(),
            usual_folder,
            room,
            zone,
        })
    }

    /// Ends every recording. The files are finished soon after.
    pub(crate) fn close(&self) {
        *lock(&self.tapes) = Tapes::default();
    }

    pub(crate) fn forget(&self, pc: &PublicKey) {
        let mut tapes = lock(&self.tapes);
        tapes.by_hand.remove(pc);
        tapes.stopped.remove(pc);
        tapes.running.remove(pc);
    }

    fn folder(&self, settings: &RecordingSettings) -> PathBuf {
        settings.folder.clone().unwrap_or_else(|| self.usual_folder.clone())
    }

    pub(crate) fn is_running(&self, id: u64) -> bool {
        self.under_way.contains(id)
    }

    pub(crate) fn index(&self) -> &RecordingIndex {
        &self.index
    }

    /// Finishes what was interrupted, and deletes what is older than the teacher wants,
    /// unless somebody still needs it. Says whether there was anything to do, and what
    /// is gone.
    fn clean_up(
        &self,
        keep_days: Option<u32>,
        now: Timestamp,
        is_needed: impl Fn(u64, &RecordingEntry) -> bool,
    ) -> (bool, Vec<u64>) {
        let mut gone = Vec::new();
        let Ok(all) = self.index.all() else { return (false, gone) };
        let mut had_work = false;
        let oldest =
            keep_days.and_then(|days| now.checked_sub((i64::from(days) * 24).hours()).ok());
        for (id, entry) in all {
            if self.is_running(id) {
                continue;
            }
            let is_old = oldest.is_some_and(|oldest| entry.began < oldest.as_millisecond())
                && !is_needed(id, &entry);
            had_work |= is_old || entry.length.is_none();
            if is_old {
                match self.delete(id, &entry) {
                    Ok(()) => gone.push(id),
                    Err(error) => tracing::warn!(%error, "an old recording could not be deleted"),
                }
            } else if entry.length.is_none()
                && let Err(error) = self.finish_late(id, &entry)
            {
                tracing::warn!(%error, "an interrupted recording could not be finished");
            }
        }
        (had_work, gone)
    }

    fn finish_late(&self, id: u64, entry: &RecordingEntry) -> Result<(), FilmError> {
        let forget = |error: StoreError| FilmError::File(io::Error::other(error));
        if !entry.path.exists() {
            // If the whole folder is away, it may come back.
            let is_gone = self.is_reachable(&entry.path);
            return if is_gone { self.index.remove(id).map_err(forget) } else { Ok(()) };
        }
        let open = || {
            let file = fs::File::options().read(true).write(true).open(&entry.path)?;
            FilmFile::open(file, &lock(&self.keys).all())
        };
        let (length, bytes) = match entry.what {
            RecordedAs::Pictures => {
                let pictures = rw_record::PictureFolder::open(&entry.path)?;
                let length = pictures.times().last().map_or(1, |last| last + 1000);
                (length, folder_size(&entry.path))
            }
            RecordedAs::Film => Film::open(open()?)?.finish()?,
            RecordedAs::Voices => Sound::open(open()?)?.finish()?,
        };
        self.index.finish(id, length, bytes).map_err(forget)?;
        self.under_way.end(id);
        Ok(())
    }

    /// Whether the folder two levels above can be seen, which holds one for every day.
    fn is_reachable(&self, path: &Path) -> bool {
        path.parent().and_then(Path::parent).is_some_and(Path::exists)
    }

    /// Deletes one recording for good.
    fn delete(&self, id: u64, entry: &RecordingEntry) -> io::Result<()> {
        let gone = match entry.what {
            RecordedAs::Pictures => delete_pictures(&entry.path),
            RecordedAs::Film | RecordedAs::Voices => fs::remove_file(&entry.path),
        };
        match gone {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if !self.is_reachable(&entry.path) {
                    return Err(error);
                }
            }
            gone => gone?,
        }
        // The folder for that day goes with its last recording.
        if let Some(day) = entry.path.parent() {
            let _ = fs::remove_dir(day);
        }
        self.index.remove(id).map_err(io::Error::other)
    }
}

/// Deletes the pictures of a recording, and the folder if nothing else is in it.
fn delete_pictures(folder: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if rw_record::is_picture_name(&entry.file_name().to_string_lossy()) {
            fs::remove_file(entry.path())?;
        }
    }
    let _ = fs::remove_dir(folder);
    Ok(())
}

fn folder_size(folder: &Path) -> u64 {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    files.filter_map(|file| file.metadata().ok()).map(|file| file.len()).sum()
}

impl Shared {
    /// Looks after recordings until the console closes.
    pub(crate) fn keep_recording(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        self.runtime.spawn(async move {
            let mut cleaned = None::<Instant>;
            loop {
                {
                    let Some(shared) = weak.upgrade() else { return };
                    if shared.is_closing() {
                        return;
                    }
                    shared.tend_recordings();
                    if cleaned.is_none_or(|cleaned| cleaned.elapsed() >= CLEAN) {
                        cleaned = Some(Instant::now());
                        shared.clean_recordings();
                    }
                }
                tokio::time::sleep(TEND).await;
            }
        });
    }

    fn clean_recordings(self: &Arc<Self>) {
        let shared = Arc::clone(self);
        let keep_days = self.settings().recording.keep_days;
        self.runtime.spawn_blocking(move || {
            let is_needed = |id, entry: &RecordingEntry| shared.sending.needs(id, entry);
            let (had_work, gone) =
                shared.recordings.clean_up(keep_days, Timestamp::now(), is_needed);
            for id in gone {
                shared.sending.forget(id);
            }
            if had_work {
                shared.emit(ConsoleEvent::RecordingChanged);
            }
        });
    }

    /// Starts and stops recordings, so that exactly those run which should.
    pub(crate) fn tend_recordings(self: &Arc<Self>) {
        let now = Timestamp::now().to_zoned_datetime(self.recordings.zone.clone());
        let day = Weekday::ALL[now.weekday().to_monday_zero_offset() as usize % 7];
        let minute = now.hour() as u16 * 60 + now.minute() as u16;
        let minute = MinuteOfDay::new(minute).unwrap_or(MinuteOfDay::MAX);
        let (settings, pcs) = {
            let settings = self.settings();
            (settings.recording.clone(), settings.pcs.clone())
        };
        let way = settings.way();
        let mut has_changed = false;
        let mut tapes = lock(&self.recordings.tapes);
        if self.is_closing() {
            return;
        }
        for pc in &pcs {
            let key = pc.key;
            let is_due = settings.is_due(pc, day, minute);
            if !is_due {
                tapes.stopped.remove(&key);
            }
            let is_wanted =
                tapes.by_hand.contains(&key) || (is_due && !tapes.stopped.contains(&key));
            let session = self.sessions().get(&key).filter(|session| session.has_told()).cloned();
            let user = session.as_ref().and_then(|session| session.user());
            let connection = session.as_ref().map(|session| session.id());
            let running = tapes.running.get(&key);
            let is_old = running.is_some_and(|running| {
                // It has written everything, and starts anew when the PC is back.
                let is_away = connection.is_none() && running.recorder.tape().since.is_none();
                let is_other = connection.is_some() && user.as_ref() != Some(&running.user);
                let is_locked_otherwise = settings.encrypt && running.keys != tapes.keys;
                running.way != way || is_locked_otherwise || is_away || is_other
            });
            if running.is_some() && (!is_wanted || is_old) {
                tapes.running.remove(&key);
                has_changed = true;
                if !is_wanted {
                    self.send(&key, &Command::Look(LookCommand::StopRecording));
                }
            }
            // Without anybody there is nothing to see.
            let Some(user) = user.filter(|_| is_wanted) else { continue };
            if !tapes.running.contains_key(&key) {
                match self.start_recorder(pc, &user, &settings) {
                    Ok(recorder) => {
                        let (way, keys) = (way.clone(), tapes.keys);
                        let running = Running { recorder, user, way, keys, asked: None };
                        tapes.running.insert(key, running);
                        has_changed = true;
                    }
                    Err(error) => tracing::error!(%error, "a recording could not be started"),
                }
            }
            if let Some(running) = tapes.running.get_mut(&key)
                && running.asked != connection
            {
                running.asked = connection;
                self.ask_for_recording(&key, way.options());
            }
        }
        drop(tapes);
        if has_changed {
            self.emit(ConsoleEvent::RecordingChanged);
        }
    }

    fn ask_for_recording(self: &Arc<Self>, pc: &PublicKey, options: RecordOptions) {
        let Some(session) = self.sessions().get(pc).cloned() else { return };
        let command = Command::Look(LookCommand::Record(options));
        let submitted = session.submit(&command);
        let (shared, pc) = (Arc::clone(self), *pc);
        self.runtime.spawn(async move {
            let Err(error) = session.finish(&shared, submitted).await else { return };
            if error == RequestError::Offline {
                return;
            }
            if let Some(running) = lock(&shared.recordings.tapes).running.get(&pc) {
                running.recorder.note_problem(error.to_string());
            }
            let (action, reason) = (command.audit_name(), error.to_string());
            shared.emit(ConsoleEvent::Failed { pc, action, reason });
            shared.emit(ConsoleEvent::RecordingChanged);
        });
    }

    /// What somebody has to know who records something from this PC.
    pub(crate) fn recording_order(
        &self,
        pc: &KnownPc,
        user: &str,
        settings: &RecordingSettings,
        must_seal: bool,
    ) -> Order {
        let recordings = &self.recordings;
        let key = lock(&recordings.keys).current.clone();
        Order {
            pc: pc.key.0,
            name: pc.label().to_owned(),
            user: (!user.is_empty()).then(|| user.to_owned()),
            folder: recordings.folder(settings),
            format: settings.format,
            quality: settings.quality,
            split: settings.split_megabytes.map(|size| u64::from(size.max(1)) << 20),
            key: key.filter(|_| must_seal),
            must_seal,
            zone: recordings.zone.clone(),
            index: recordings.index.clone(),
            under_way: recordings.under_way.clone(),
            room: Arc::clone(&recordings.room),
        }
    }

    fn start_recorder(
        self: &Arc<Self>,
        pc: &KnownPc,
        user: &str,
        settings: &RecordingSettings,
    ) -> io::Result<Recorder> {
        // Pictures are ordinary files, which only a film can hide.
        let must_seal = settings.encrypt && settings.format != RecordingFormat::Pictures;
        let order = self.recording_order(pc, user, settings, must_seal);
        let (weak, again_pc) = (Arc::downgrade(self), pc.key);
        let again = move || {
            if let Some(shared) = weak.upgrade() {
                let _runtime = shared.runtime.enter();
                shared.send(&again_pc, &Command::Look(LookCommand::Refresh(RECORDING)));
            }
        };
        let weak = Arc::downgrade(self);
        let changed = move || {
            if let Some(shared) = weak.upgrade() {
                shared.emit(ConsoleEvent::RecordingChanged);
            }
        };
        Recorder::start(order, Box::new(again), Box::new(changed), self.whole())
    }

    /// Records a picture if it is for that, and returns it if it isn't.
    pub(crate) fn record(&self, pc: &PublicKey, packet: MediaPacket) -> Option<MediaPacket> {
        if packet.stream != RECORDING {
            return Some(packet);
        }
        if let Some(running) = lock(&self.recordings.tapes).running.get(pc) {
            running.recorder.pass(Job::Picture { packet, at: Instant::now() });
        }
        None
    }

    /// A connection has ended, and no newer one took over.
    pub(crate) fn left_recording(&self, pc: &PublicKey) {
        if let Some(running) = lock(&self.recordings.tapes).running.get(pc) {
            running.recorder.pass(Job::Gone { at: Instant::now() });
        }
    }
}

impl ConsoleHandle {
    /// Starts or stops recording by hand. PCs that are away are recorded when they are
    /// back.
    pub fn record(&self, pcs: &[PublicKey], on: bool) {
        {
            let mut tapes = lock(&self.shared.recordings.tapes);
            for pc in pcs {
                if on {
                    tapes.by_hand.insert(*pc);
                    tapes.stopped.remove(pc);
                } else {
                    tapes.by_hand.remove(pc);
                    tapes.stopped.insert(*pc);
                }
            }
        }
        self.shared.tend_recordings();
    }

    /// Every PC whose screen is being recorded, also while it is away for a moment, and
    /// those that the teacher wants to record as soon as somebody signs in.
    pub fn recording_now(&self) -> HashMap<PublicKey, RecordingNow> {
        let tapes = lock(&self.shared.recordings.tapes);
        let waiting = RecordingNow { since: None, bytes: 0, problem: None, by_hand: true };
        let mut now: HashMap<PublicKey, RecordingNow> =
            tapes.by_hand.iter().map(|pc| (*pc, waiting.clone())).collect();
        now.extend(tapes.running.iter().map(|(pc, running)| {
            let tape = running.recorder.tape();
            let by_hand = tapes.by_hand.contains(pc);
            let (since, bytes, problem) = (tape.since, tape.bytes, tape.problem);
            (*pc, RecordingNow { since, bytes, problem, by_hand })
        }));
        now
    }

    /// Changes how recordings are made. Those under way go on in new files, if that
    /// makes a difference to them.
    pub fn set_recording(&self, settings: RecordingSettings) -> Result<(), StoreError> {
        self.shared.change(|all| all.recording = settings)?;
        self.shared.tend_recordings();
        self.shared.clean_recordings();
        Ok(())
    }

    /// The folder in which new recordings go.
    pub fn recording_folder(&self) -> PathBuf {
        self.folder_for(&self.shared.settings().recording)
    }

    /// The folder in which recordings would go with these settings.
    pub fn folder_for(&self, settings: &RecordingSettings) -> PathBuf {
        self.shared.recordings.folder(settings)
    }

    /// `current` encrypts new recordings, and what is being recorded right now goes on in
    /// a new file. The older ones only open recordings from before.
    pub fn set_recording_keys(&self, current: Option<RecordingKey>, older: Vec<RecordingKey>) {
        *lock(&self.shared.recordings.keys) = Keys { current, older };
        lock(&self.shared.recordings.tapes).keys += 1;
        self.shared.tend_recordings();
        // Perhaps one was missing to finish an interrupted recording.
        self.shared.clean_recordings();
    }

    /// Opens older recordings with this key too, until the console closes.
    pub fn remember_recording_key(&self, key: RecordingKey) {
        lock(&self.shared.recordings.keys).older.push(key);
    }

    /// All keys that open recordings.
    pub fn recording_keys(&self) -> Vec<RecordingKey> {
        lock(&self.shared.recordings.keys).all()
    }

    /// Whether new recordings can be encrypted.
    pub fn has_recording_key(&self) -> bool {
        lock(&self.shared.recordings.keys).current.is_some()
    }

    /// Every recording that was made here, newest first.
    pub fn recordings(&self) -> Result<Vec<Recorded>, StoreError> {
        let recordings = &self.shared.recordings;
        let all = recordings.index.all()?.into_iter();
        Ok(all
            .map(|(id, entry)| Recorded { id, entry, is_running: recordings.is_running(id) })
            .collect())
    }

    /// Deletes a recording for good. One that is still being written stays.
    pub fn delete_recording(&self, id: u64) -> io::Result<()> {
        let recordings = &self.shared.recordings;
        if recordings.is_running(id) {
            return Err(io::Error::other("it is still being recorded"));
        }
        let Some(entry) = recordings.index.get(id).map_err(io::Error::other)? else {
            return Ok(());
        };
        let deleted = recordings.delete(id, &entry);
        if deleted.is_ok() {
            self.shared.sending.forget(id);
        }
        self.shared.note_recording("look.record.delete", &entry, &deleted);
        deleted
    }

    /// Writes a recording as an ordinary file, which is MP4 for a screen and WAV for a
    /// conversation. This can take a while. One that is still being written has to end
    /// first.
    ///
    /// `progress` hears how much is done, from 0 to 1, and says whether to go on. The
    /// result is whether it was allowed to.
    pub fn copy_recording(
        &self,
        id: u64,
        to: &Path,
        progress: impl FnMut(f32) -> bool,
    ) -> Result<bool, FilmError> {
        let recordings = &self.shared.recordings;
        if recordings.is_running(id) {
            return Err(FilmError::File(io::Error::other("it is still being recorded")));
        }
        let entry = recordings.index.get(id).map_err(io::Error::other)?;
        let entry = entry.ok_or(io::Error::from(io::ErrorKind::NotFound))?;
        let keys = self.recording_keys();
        let copied = match entry.what {
            RecordedAs::Voices => save_as_wav(&entry.path, &keys, to, progress),
            _ => save_as_mp4(&entry.path, &keys, to, progress),
        };
        if !matches!(copied, Ok(false)) {
            self.shared.note_recording("look.record.copy", &entry, &copied);
        }
        copied
    }
}

impl Shared {
    /// Recordings show what somebody did, so what happens to them is noted as well.
    pub(crate) fn note_recording<T, E: std::fmt::Display>(
        &self,
        action: &str,
        entry: &RecordingEntry,
        result: &Result<T, E>,
    ) {
        let began = Timestamp::from_millisecond(entry.began).unwrap_or_default();
        let began = began.to_zoned_datetime(self.recordings.zone.clone());
        let record = ActionRecord {
            actor: self.settings().display_name.clone(),
            target: entry.name.clone(),
            action: action.into(),
            detail: began.strftime("%Y-%m-%d %H:%M").to_string(),
            outcome: match result {
                Ok(_) => Outcome::Done,
                Err(error) => Outcome::Refused(error.to_string()),
            },
        };
        self.write_down(record);
    }

    /// Hears the number of each recording that nobody writes any more. It is given away
    /// only once.
    pub(crate) fn ended_recordings(&self) -> Option<UnboundedReceiver<u64>> {
        lock(&self.recordings.ended).take()
    }
}

#[cfg(test)]
mod tests {
    use rw_policy::schedule::{DaySet, WeeklyWindow};

    use super::*;

    fn pc(seed: u8, group: &[&str]) -> KnownPc {
        KnownPc {
            key: PublicKey([seed; 32]),
            name: format!("LAB-{seed:02}"),
            nickname: None,
            address: None,
            group: group.iter().map(|&name| name.to_owned()).collect(),
            place: None,
            cards: vec![],
            server: None,
        }
    }

    #[test]
    fn a_schedule_says_who_is_recorded_when() {
        let at = |hour: u16| MinuteOfDay::new(hour * 60).unwrap();
        let days: DaySet = [Weekday::Monday].into_iter().collect();
        let mut settings = RecordingSettings {
            times: WeeklySchedule {
                windows: vec![WeeklyWindow { days, start: at(9), end: at(10) }],
            },
            whom: RecordWhom::Group(vec!["Year 8".into()]),
            ..RecordingSettings::default()
        };
        let (inside, other) = (pc(1, &["Year 8", "Blue"]), pc(2, &["Year 9"]));
        assert!(!settings.is_due(&inside, Weekday::Monday, at(9)), "only by hand");
        settings.when = RecordWhen::Times;
        assert!(settings.is_due(&inside, Weekday::Monday, at(9)));
        assert!(!settings.is_due(&other, Weekday::Monday, at(9)));
        assert!(!settings.is_due(&inside, Weekday::Monday, at(10)));
        assert!(!settings.is_due(&inside, Weekday::Tuesday, at(9)));
        settings.when = RecordWhen::Always;
        settings.whom = RecordWhom::Pcs(vec![other.key]);
        assert!(settings.is_due(&other, Weekday::Sunday, at(3)));
        assert!(!settings.is_due(&inside, Weekday::Sunday, at(3)));
        settings.whom = RecordWhom::Everyone;
        assert!(settings.is_due(&inside, Weekday::Sunday, at(3)));
        // A group that was emptied by mistake isn't everyone.
        settings.whom = RecordWhom::Group(vec![]);
        assert!(!settings.is_due(&inside, Weekday::Sunday, at(3)));
    }

    #[test]
    fn only_what_matters_to_a_file_starts_a_new_one() {
        let before = RecordingSettings::default();
        let later =
            RecordingSettings { keep_days: Some(30), when: RecordWhen::Always, ..before.clone() };
        assert_eq!(before.way(), later.way());
        let sharper = RecordingSettings { quality: 80, ..before.clone() };
        assert_ne!(before.way(), sharper.way());
    }

    #[test]
    fn deleting_leaves_what_others_put_there() {
        let folder = tempfile::tempdir().unwrap();
        let day = folder.path().join("2026-12-29");
        let pictures = day.join("Amira 10.15.03");
        fs::create_dir_all(&pictures).unwrap();
        fs::write(pictures.join(rw_record::picture_name(1, (10, 15, 3))), "x").unwrap();
        fs::write(pictures.join("notes.txt"), "mine").unwrap();
        let unknown: Room = Arc::new(|_| None);
        let index = folder.path().join("recordings.redb");
        let recordings =
            Recordings::open(index, folder.path().into(), unknown, TimeZone::UTC).unwrap();
        let entry = RecordingEntry {
            pc: [1; 32],
            name: "Amira".into(),
            user: None,
            path: pictures.clone(),
            what: RecordedAs::Pictures,
            is_sealed: false,
            began: 0,
            length: Some(1),
            bytes: 1,
        };
        let id = recordings.index.add(&entry).unwrap();
        recordings.clean_up(Some(30), Timestamp::now(), |_, _| false);
        assert_eq!(recordings.index.get(id).unwrap(), None);
        assert_eq!(fs::read_dir(&pictures).unwrap().count(), 1, "only the notes are left");
    }

    #[test]
    fn a_folder_that_is_away_keeps_its_entries() {
        let folder = tempfile::tempdir().unwrap();
        let unknown: Room = Arc::new(|_| None);
        let index = folder.path().join("recordings.redb");
        let recordings =
            Recordings::open(index, folder.path().into(), unknown, TimeZone::UTC).unwrap();
        let entry = |path: PathBuf, length| RecordingEntry {
            pc: [1; 32],
            name: "Amira".into(),
            user: None,
            path,
            what: RecordedAs::Film,
            is_sealed: false,
            began: 0,
            length,
            bytes: 1,
        };
        let away = folder.path().join("server").join("2026-12-29").join("a.mp4");
        let deleted = folder.path().join("2026-12-29").join("b.mp4");
        let kept = [Some(5), None].map(|length| recordings.index.add(&entry(away.clone(), length)));
        for length in [Some(5), None] {
            recordings.index.add(&entry(deleted.clone(), length)).unwrap();
        }
        recordings.clean_up(Some(30), Timestamp::now(), |_, _| false);
        let left: Vec<u64> = recordings.index.all().unwrap().iter().map(|(id, _)| *id).collect();
        let kept: Vec<u64> = kept.into_iter().map(Result::unwrap).rev().collect();
        assert_eq!(left, kept, "the server may be back tomorrow");
    }
}
