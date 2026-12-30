//! Writes what one student's screen shows into files, on a thread of its own. A slow or
//! missing drive then holds nobody else up.

use std::{
    collections::HashSet,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

use bytes::Bytes;
use jiff::{Timestamp, tz::TimeZone};
use rw_media::{H264Encoder, jpeg};
use rw_proto::{MediaPacket, MediaPayload};
use rw_record::{FilmFile, FilmWriter, Header, Kind, Parameters, RecordingKey, picture_name};
use rw_store::{RecordedAs, RecordingEntry, RecordingIndex, file_name, reserve_name};
use tokio::sync::mpsc::UnboundedSender;

use crate::{RecordingFormat, recording::Room};

/// Pictures that may wait for the drive. Beyond that some are left out.
const WAITING: usize = 24;
pub(crate) const TICK: Duration = Duration::from_secs(1);
/// How long a PC may be away before its film ends. A short dropout doesn't cut it.
const PATIENCE: Duration = Duration::from_secs(60);
/// How long to wait after something went wrong with the drive.
const RETRY: Duration = Duration::from_secs(10);
pub(crate) const ROOM_CHECK: Duration = Duration::from_secs(10);
/// Recording stops before the drive is full, so that everything else goes on working.
pub(crate) const SPARE_ROOM: u64 = 1 << 30;
/// Larger pictures than this aren't from a screen.
pub(crate) const MOST_PIXELS: u32 = 16_384 * 8_192;

pub(crate) enum Job {
    Picture {
        packet: MediaPacket,
        at: Instant,
    },
    /// The connection has ended.
    Gone {
        at: Instant,
    },
}

/// How things stand with one recording, for the teacher.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tape {
    /// When the current file began. `None` while there is none.
    pub(crate) since: Option<Timestamp>,
    /// Bytes in all files since recording started.
    pub(crate) bytes: u64,
    pub(crate) problem: Option<String>,
}

/// What a recorder has to know.
pub(crate) struct Order {
    pub(crate) pc: [u8; 32],
    pub(crate) name: String,
    pub(crate) user: Option<String>,
    pub(crate) folder: PathBuf,
    pub(crate) format: RecordingFormat,
    pub(crate) quality: u8,
    /// In bytes.
    pub(crate) split: Option<u64>,
    pub(crate) key: Option<RecordingKey>,
    /// Without a key, nothing may be written then.
    pub(crate) must_seal: bool,
    pub(crate) zone: TimeZone,
    pub(crate) index: RecordingIndex,
    pub(crate) under_way: UnderWay,
    pub(crate) room: Room,
}

impl Order {
    pub(crate) fn check_room(&self) -> Result<(), String> {
        match (self.room)(&self.folder) {
            Some(room) if room < SPARE_ROOM => {
                Err("the drive for recordings is nearly full".to_owned())
            }
            _ => Ok(()),
        }
    }

    /// Where the next file or folder goes: a folder for every day, and the name and time.
    fn path(&self, at: Instant, ending: &str) -> Result<PathBuf, String> {
        let began = moment(at).to_zoned_datetime(self.zone.clone());
        let day = self.folder.join(began.strftime("%Y-%m-%d").to_string());
        fs::create_dir_all(&day).map_err(|error| explain(&error))?;
        self.check_room()?;
        if self.must_seal && self.key.is_none() {
            return Err("there is no password for encrypted recordings yet".to_owned());
        }
        let name = file_name(&self.name);
        Ok(day.join(format!("{name} {}{ending}", began.strftime("%H.%M.%S"))))
    }

    /// Makes the next file, encrypted if there is a key.
    pub(crate) fn create(&self, at: Instant, ending: &str) -> Result<(PathBuf, FilmFile), String> {
        let ending = if self.key.is_some() { SEALED } else { ending };
        let path = self.path(at, ending)?;
        let open = || {
            let path = reserve_name(&path)?;
            let file = File::options().read(true).write(true).open(&path)?;
            Ok((path, FilmFile::create(file, self.key.as_ref())?))
        };
        open().map_err(|error| explain(&error))
    }

    /// What players show above it.
    pub(crate) fn title(&self) -> String {
        match &self.user {
            Some(user) if *user != self.name => format!("{} ({user})", self.name),
            _ => self.name.clone(),
        }
    }

    /// Puts a recording that has just begun into the list.
    pub(crate) fn enter(
        &self,
        path: PathBuf,
        what: RecordedAs,
        at: Instant,
    ) -> Result<Mark, String> {
        let entry = RecordingEntry {
            pc: self.pc,
            name: self.name.clone(),
            user: self.user.clone(),
            path,
            what,
            is_sealed: self.key.is_some(),
            began: moment(at).as_millisecond(),
            length: None,
            bytes: 0,
        };
        let id = self.index.add(&entry).map_err(|error| error.to_string())?;
        Ok(Mark::new(id, &self.under_way))
    }
}

/// Knows the recordings that somebody is writing right now, by their numbers.
#[derive(Clone, Default)]
pub(crate) struct UnderWay {
    ids: Arc<Mutex<HashSet<u64>>>,
    /// Hears the number of each one that nobody writes any more.
    ended: Option<UnboundedSender<u64>>,
}

impl UnderWay {
    pub(crate) fn telling(ended: UnboundedSender<u64>) -> Self {
        Self { ids: Arc::default(), ended: Some(ended) }
    }

    fn ids(&self) -> MutexGuard<'_, HashSet<u64>> {
        self.ids.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn contains(&self, id: u64) -> bool {
        self.ids().contains(&id)
    }

    pub(crate) fn end(&self, id: u64) {
        self.ids().remove(&id);
        if let Some(ended) = &self.ended {
            let _ = ended.send(id);
        }
    }
}

/// Asks the student PC for a complete picture.
pub(crate) type Again = Box<dyn Fn() + Send>;
/// Something in the [`Tape`] has changed that the teacher should see soon.
pub(crate) type Changed = Box<dyn Fn() + Send>;

/// The way to a recorder. Dropping it finishes the recording.
pub(crate) struct Recorder {
    jobs: SyncSender<Job>,
    tape: Arc<Mutex<Tape>>,
}

impl Recorder {
    /// `whole` is held until everything is on the drive.
    pub(crate) fn start(
        order: Order,
        again: Again,
        changed: Changed,
        whole: Arc<()>,
    ) -> io::Result<Self> {
        let (jobs, inbox) = sync_channel(WAITING);
        let tape = Arc::<Mutex<Tape>>::default();
        let desk = Desk {
            order,
            again,
            changed,
            tape: Arc::clone(&tape),
            film: None,
            expected: None,
            asked: None,
            retry: None,
            gone: None,
            converter: None,
        };
        thread::Builder::new().name("rw-record".into()).spawn(move || {
            desk.work(&inbox);
            drop(whole);
        })?;
        Ok(Self { jobs, tape })
    }

    /// Never waits.
    pub(crate) fn pass(&self, job: Job) {
        if let Err(TrySendError::Full(_)) = self.jobs.try_send(job) {
            tracing::warn!("a picture was not recorded, because the drive is too slow");
        }
    }

    pub(crate) fn tape(&self) -> Tape {
        self.tape.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub(crate) fn note_problem(&self, problem: String) {
        self.tape.lock().unwrap_or_else(PoisonError::into_inner).problem = Some(problem);
    }
}

/// One file, or one folder of pictures.
struct Recording {
    mark: Mark,
    began: Instant,
    path: PathBuf,
    what: What,
    /// Bytes of the files before this one.
    before: u64,
    checked: Instant,
}

/// Says that a recording is under way, for as long as this exists.
pub(crate) struct Mark {
    pub(crate) id: u64,
    under_way: UnderWay,
}

impl Mark {
    fn new(id: u64, under_way: &UnderWay) -> Self {
        under_way.ids().insert(id);
        Self { id, under_way: under_way.clone() }
    }
}

impl Drop for Mark {
    fn drop(&mut self) {
        self.under_way.end(self.id);
    }
}

enum What {
    Film { writer: FilmWriter<FilmFile>, size: (u16, u16), parameters: Parameters },
    Pictures { count: usize, bytes: u64 },
}

impl Recording {
    fn bytes(&self) -> u64 {
        match &self.what {
            What::Film { writer, .. } => writer.length(),
            What::Pictures { bytes, .. } => *bytes,
        }
    }
}

struct Desk {
    order: Order,
    again: Again,
    changed: Changed,
    tape: Arc<Mutex<Tape>>,
    film: Option<Recording>,
    /// The number of the next packet, if none is missing.
    expected: Option<u32>,
    /// When a complete picture was asked for the last time.
    asked: Option<Instant>,
    /// Nothing is written until then, because something went wrong.
    retry: Option<Instant>,
    gone: Option<Instant>,
    /// Makes a video out of single pictures, if the student PC can't.
    converter: Option<H264Encoder>,
}

impl Desk {
    fn work(mut self, inbox: &Receiver<Job>) {
        loop {
            match inbox.recv_timeout(TICK) {
                Ok(Job::Picture { packet, at }) => {
                    self.gone = None;
                    if let Err(problem) = self.take(packet, at) {
                        self.fail(problem);
                    }
                }
                Ok(Job::Gone { at }) => {
                    self.gone = Some(at);
                    self.expected = None;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.look_after(Instant::now());
        }
        let end = self.gone.unwrap_or_else(Instant::now);
        if let Err(problem) = self.finish(end) {
            tracing::error!(problem, "a recording could not be finished");
        }
    }

    /// Does what is due without a picture.
    fn look_after(&mut self, now: Instant) {
        if let Some(gone) = self.gone.filter(|gone| now - *gone >= PATIENCE)
            && let Err(problem) = self.finish(gone)
        {
            self.fail(problem);
        }
        if self.retry.is_some_and(|retry| now >= retry) {
            self.retry = None;
            // On a screen where nothing happens, no picture would come by itself.
            self.ask();
        }
        let is_due = self.film.as_ref().is_some_and(|film| now - film.checked >= ROOM_CHECK);
        if is_due {
            if let Some(film) = &mut self.film {
                film.checked = now;
            }
            if let Err(problem) = self.order.check_room() {
                let _ = self.finish(now);
                self.fail(problem);
            }
        }
    }

    fn ask(&mut self) {
        let now = Instant::now();
        if self.asked.is_none_or(|asked| now - asked >= TICK) {
            self.asked = Some(now);
            (self.again)();
        }
    }

    fn change(&self, change: impl FnOnce(&mut Tape)) {
        let mut tape = self.tape.lock().unwrap_or_else(PoisonError::into_inner);
        let before = tape.clone();
        change(&mut tape);
        let is_news = (before.since, &before.problem) != (tape.since, &tape.problem);
        drop(tape);
        if is_news {
            (self.changed)();
        }
    }

    fn fail(&mut self, problem: String) {
        tracing::warn!(problem, "a screen is not being recorded");
        // What is in the file so far can still be watched.
        self.film = None;
        self.retry = Some(Instant::now() + RETRY);
        self.change(|tape| {
            tape.since = None;
            tape.problem = Some(problem);
        });
    }

    fn take(&mut self, packet: MediaPacket, at: Instant) -> Result<(), String> {
        let is_next = self.expected == Some(packet.sequence);
        self.expected = Some(packet.sequence.wrapping_add(1));
        if self.retry.is_some() {
            self.expected = None;
            return Ok(());
        }
        let size = (packet.width, packet.height);
        match (packet.payload, self.order.format) {
            (MediaPayload::Picture(jpeg), RecordingFormat::Pictures) => {
                self.save_picture(&jpeg, at)
            }
            (MediaPayload::Picture(jpeg), _) => {
                let (is_key, data) = self.convert(&jpeg)?;
                self.save_frame(size, is_key, &data, at)
            }
            (MediaPayload::H264 { key, data }, _) if key || (is_next && self.film.is_some()) => {
                self.save_frame(size, key, &data, at)
            }
            (MediaPayload::H264 { .. }, _) => {
                // It builds on a picture that isn't here.
                self.expected = None;
                self.ask();
                Ok(())
            }
            // Nobody is signed in, or it is a kind of picture nobody asked for.
            (MediaPayload::State(_) | MediaPayload::Patches(_), _) => Ok(()),
        }
    }

    fn convert(&mut self, picture: &[u8]) -> Result<(bool, Bytes), String> {
        let frame = jpeg::decode(picture, MOST_PIXELS).map_err(|error| error.to_string())?;
        let needs_key = self.film.is_none();
        let converter =
            self.converter.get_or_insert_with(|| H264Encoder::for_recording(self.order.quality));
        match converter.encode(&frame, needs_key) {
            Ok(Some(MediaPayload::H264 { key, data })) => Ok((key, data)),
            Ok(_) | Err(_) => {
                Err("neither PC can make videos, so choose pictures instead".to_owned())
            }
        }
    }

    fn save_frame(
        &mut self,
        wanted: (u16, u16),
        is_key: bool,
        data: &[u8],
        at: Instant,
    ) -> Result<(), String> {
        let found = if is_key { Parameters::find(data) } else { None };
        if let (Some(film), Some(found)) = (&self.film, &found) {
            let fits = matches!(&film.what, What::Film { size, parameters, .. }
                if *size == wanted && parameters == found);
            if !fits || self.is_full(film) {
                self.finish(at)?;
            }
        }
        if self.film.is_none() {
            let Some(parameters) = found else {
                self.ask();
                return Ok(());
            };
            self.film = Some(self.start_film(wanted, parameters, at)?);
            self.say_started();
        }
        let Some(film) = &mut self.film else { return Ok(()) };
        let What::Film { writer, .. } = &mut film.what else { return Ok(()) };
        let time = (at - film.began).as_millis() as u64;
        writer
            .add(time, is_key, data)
            .and_then(|()| writer.flush())
            .map_err(|error| explain(&error))?;
        let bytes = film.before + film.bytes();
        self.change(|tape| tape.bytes = bytes);
        // The next file has to begin with a complete picture.
        if self.film.as_ref().is_some_and(|film| self.is_full(film)) {
            self.ask();
        }
        Ok(())
    }

    fn save_picture(&mut self, picture: &[u8], at: Instant) -> Result<(), String> {
        if self.film.as_ref().is_some_and(|film| self.is_full(film)) {
            self.finish(at)?;
        }
        if self.film.is_none() {
            let wanted = self.order.path(at, "")?;
            let folder = free_folder(&wanted).map_err(|error| explain(&error))?;
            let what = What::Pictures { count: 0, bytes: 0 };
            self.film = Some(self.start(folder, what, at)?);
            self.say_started();
        }
        let clock = moment(at).to_zoned_datetime(self.order.zone.clone());
        let clock = (clock.hour(), clock.minute(), clock.second());
        let Some(film) = &mut self.film else { return Ok(()) };
        let What::Pictures { count, bytes } = &mut film.what else { return Ok(()) };
        *count += 1;
        *bytes += picture.len() as u64;
        fs::write(film.path.join(picture_name(*count, clock)), picture)
            .map_err(|error| explain(&error))?;
        let bytes = film.before + film.bytes();
        self.change(|tape| tape.bytes = bytes);
        Ok(())
    }

    fn is_full(&self, film: &Recording) -> bool {
        self.order.split.is_some_and(|most| film.bytes() >= most)
    }

    fn start_film(
        &self,
        size: (u16, u16),
        parameters: Parameters,
        at: Instant,
    ) -> Result<Recording, String> {
        let (kind, ending) = match self.order.format {
            RecordingFormat::Mkv => (Kind::Mkv, ".mkv"),
            RecordingFormat::Mp4 | RecordingFormat::Pictures => (Kind::Mp4, ".mp4"),
        };
        let (path, file) = self.order.create(at, ending)?;
        let header = Header {
            width: u32::from(size.0).next_multiple_of(2),
            height: u32::from(size.1).next_multiple_of(2),
            parameters: parameters.clone(),
            began: moment(at).as_millisecond(),
            title: self.order.title(),
        };
        let writer = FilmWriter::new(kind, file, header).map_err(|error| explain(&error))?;
        self.start(path, What::Film { writer, size, parameters }, at)
    }

    fn start(&self, path: PathBuf, what: What, at: Instant) -> Result<Recording, String> {
        let recorded = match &what {
            What::Film { .. } => RecordedAs::Film,
            What::Pictures { .. } => RecordedAs::Pictures,
        };
        let mark = self.order.enter(path.clone(), recorded, at)?;
        let before = self.tape.lock().unwrap_or_else(PoisonError::into_inner).bytes;
        Ok(Recording { mark, began: at, path, what, before, checked: at })
    }

    fn say_started(&self) {
        let since = self.film.as_ref().map(|film| moment(film.began));
        self.change(|tape| {
            tape.since = since;
            tape.problem = None;
        });
    }

    /// Ends the current file, if there is one.
    fn finish(&mut self, end: Instant) -> Result<(), String> {
        let Some(film) = self.film.take() else { return Ok(()) };
        let length = (end.saturating_duration_since(film.began).as_millis() as u64).max(1);
        let mut bytes = film.bytes();
        if let What::Film { writer, .. } = film.what {
            writer.finish(length).map_err(|error| explain(&error))?;
            bytes = fs::metadata(&film.path).map_or(bytes, |file| file.len());
        }
        self.converter = None;
        let finished = self.order.index.finish(film.mark.id, length, bytes);
        // Whoever hears of the change finds a finished recording that can be deleted.
        drop(film.mark);
        self.change(|tape| {
            tape.since = None;
            tape.bytes = film.before + bytes;
        });
        finished.map_err(|error| error.to_string())
    }
}

/// How encrypted recordings end. Windows then knows that no player can open them.
pub(crate) const SEALED: &str = ".rwrec";

/// The time of day at some point in the past.
pub(crate) fn moment(at: Instant) -> Timestamp {
    Timestamp::now() - at.elapsed()
}

/// Makes a folder with a name that is still free.
fn free_folder(wanted: &Path) -> io::Result<PathBuf> {
    for number in 1..1000 {
        let mut name = wanted.as_os_str().to_owned();
        if number > 1 {
            name.push(format!(" ({number})"));
        }
        match fs::create_dir(&name) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            made => return made.map(|()| name.into()),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Says what went wrong with the folder for recordings.
pub(crate) fn explain(error: &io::Error) -> String {
    use io::ErrorKind;
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => {
            "the drive for recordings is full".into()
        }
        ErrorKind::PermissionDenied => "you aren't allowed to write there".into(),
        ErrorKind::NotFound
        | ErrorKind::NetworkUnreachable
        | ErrorKind::HostUnreachable
        | ErrorKind::NotConnected => "the folder for recordings can't be reached".into(),
        _ => format!("the folder for recordings: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    use rw_media::{Frame, TestPattern, h264::probe};
    use rw_proto::StreamId;
    use rw_record::Film;
    use tempfile::TempDir;

    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    /// A recorder without a thread, and someone who sends it pictures.
    struct Rig {
        desk: Desk,
        folder: TempDir,
        asked: Arc<AtomicUsize>,
        room: Arc<AtomicU64>,
        encoder: H264Encoder,
        source: TestPattern,
        start: Instant,
        sequence: u32,
    }

    impl Rig {
        fn new(format: RecordingFormat, split: Option<u64>) -> Self {
            let folder = tempfile::tempdir().unwrap();
            let asked = Arc::<AtomicUsize>::default();
            let room = Arc::new(AtomicU64::new(u64::MAX));
            let order = Order {
                pc: [1; 32],
                name: "Zoë / LAB-01".into(),
                user: Some("zoe".into()),
                folder: folder.path().join("Recordings"),
                format,
                quality: 60,
                split,
                key: None,
                must_seal: false,
                zone: TimeZone::UTC,
                index: RecordingIndex::open(folder.path().join("recordings.redb")).unwrap(),
                under_way: UnderWay::default(),
                room: {
                    let room = Arc::clone(&room);
                    Arc::new(move |_| Some(room.load(Ordering::Relaxed)))
                },
            };
            let desk = Desk {
                order,
                again: {
                    let asked = Arc::clone(&asked);
                    Box::new(move || {
                        asked.fetch_add(1, Ordering::Relaxed);
                    })
                },
                changed: Box::new(|| {}),
                tape: Arc::default(),
                film: None,
                expected: None,
                asked: None,
                retry: None,
                gone: None,
                converter: None,
            };
            Self {
                desk,
                folder,
                asked,
                room,
                encoder: H264Encoder::for_recording(60),
                source: TestPattern::new(4, 320, 180),
                start: Instant::now(),
                sequence: 0,
            }
        }

        fn frame(&self, step: u64) -> Frame {
            self.source.frame_at(step)
        }

        fn pass(&mut self, step: u64, payload: MediaPayload) -> Result<(), String> {
            let sequence = self.sequence;
            self.sequence += 1;
            let stream = StreamId(999);
            let packet = MediaPacket { stream, sequence, width: 320, height: 180, payload };
            let at = self.start + SECOND * step as u32;
            let result = self.desk.take(packet, at);
            if let Err(problem) = &result {
                self.desk.fail(problem.clone());
            }
            result
        }

        fn film(&mut self, step: u64, key: bool) -> Result<(), String> {
            let frame = self.frame(step);
            let payload = self.encoder.encode(&frame, key).unwrap().unwrap();
            self.pass(step, payload)
        }

        fn picture(&mut self, step: u64) -> Result<(), String> {
            let jpeg = jpeg::encode(&self.frame(step), 80).unwrap();
            self.pass(step, MediaPayload::Picture(jpeg))
        }

        fn entries(&self) -> Vec<RecordingEntry> {
            let all = self.desk.order.index.all().unwrap();
            all.into_iter().rev().map(|(_, entry)| entry).collect()
        }

        fn asked(&self) -> usize {
            self.asked.load(Ordering::Relaxed)
        }
    }

    fn times(path: &Path) -> Vec<u64> {
        let film = Film::open_path(path, &[]).unwrap();
        assert!(film.is_finished());
        film.pictures().iter().map(|picture| picture.time).collect()
    }

    #[test]
    fn a_film_needs_a_key_frame_to_begin_and_after_a_gap() {
        if !probe().encode {
            return;
        }
        let mut rig = Rig::new(RecordingFormat::Mp4, None);
        rig.film(0, true).unwrap();
        rig.film(1, false).unwrap();
        // One gets lost on the way.
        rig.film(2, false).unwrap();
        rig.sequence += 1;
        assert_eq!(rig.asked(), 0);
        rig.film(3, false).unwrap();
        assert_eq!(rig.asked(), 1);
        rig.film(4, false).unwrap();
        rig.film(5, true).unwrap();
        rig.film(6, false).unwrap();
        rig.desk.finish(rig.start + SECOND * 9).unwrap();

        let [entry] = &rig.entries()[..] else { panic!("one film") };
        assert_eq!(times(&entry.path), [0, 1000, 2000, 5000, 6000]);
        assert_eq!((entry.length, entry.user.as_deref()), (Some(9000), Some("zoe")));
        assert_eq!(entry.bytes, fs::metadata(&entry.path).unwrap().len());
        let name = entry.path.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with("Zoë _ LAB-01 ") && name.ends_with(".mp4"), "{name}");
        let film = Film::open_path(&entry.path, &[]).unwrap();
        assert_eq!(film.header().title, "Zoë / LAB-01 (zoe)");
        assert_eq!((film.header().width, film.header().height), (320, 180));
    }

    #[test]
    fn a_large_film_is_split_where_a_player_can_begin() {
        if !probe().encode {
            return;
        }
        let mut rig = Rig::new(RecordingFormat::Mkv, Some(2_000));
        rig.film(0, true).unwrap();
        let mut keys = 0;
        for step in 1..12 {
            // The PC answers with a complete picture as soon as it is asked for one.
            let is_asked = rig.asked() > keys;
            keys = rig.asked();
            rig.desk.asked = None;
            rig.film(step, is_asked).unwrap();
        }
        rig.desk.finish(rig.start + SECOND * 12).unwrap();
        let entries = rig.entries();
        assert!(entries.len() > 2, "{entries:?}");
        let count: usize = entries.iter().map(|entry| times(&entry.path).len()).sum();
        assert_eq!(count, 12, "no picture is lost between two files");
        let bytes: u64 = entries.iter().map(|entry| entry.bytes).sum();
        assert_eq!(rig.desk.tape.lock().unwrap().bytes, bytes);
    }

    #[test]
    fn another_size_begins_another_film() {
        if !probe().encode {
            return;
        }
        let mut rig = Rig::new(RecordingFormat::Mp4, None);
        rig.film(0, true).unwrap();
        let small = TestPattern::new(4, 200, 300).frame_at(1);
        let payload = rig.encoder.encode(&small, false).unwrap().unwrap();
        let stream = StreamId(999);
        let packet = MediaPacket { stream, sequence: 1, width: 200, height: 300, payload };
        rig.desk.take(packet, rig.start + SECOND).unwrap();
        rig.desk.finish(rig.start + SECOND * 2).unwrap();
        let sizes: Vec<_> = rig
            .entries()
            .iter()
            .map(|entry| Film::open_path(&entry.path, &[]).unwrap().header().clone())
            .map(|header| (header.width, header.height))
            .collect();
        assert_eq!(sizes, [(320, 180), (200, 300)]);
    }

    #[test]
    fn a_dropout_does_not_end_a_film_but_a_long_absence_does() {
        if !probe().encode {
            return;
        }
        let mut rig = Rig::new(RecordingFormat::Mp4, None);
        rig.film(0, true).unwrap();
        for (gone, back) in [(5, 40), (50, 200)] {
            rig.desk.gone = Some(rig.start + SECOND * gone);
            rig.desk.look_after(rig.start + SECOND * back);
            rig.desk.gone = None;
            rig.encoder = H264Encoder::for_recording(60);
            rig.film(u64::from(back), true).unwrap();
        }
        rig.desk.finish(rig.start + SECOND * 201).unwrap();
        let entries = rig.entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(times(&entries[0].path), [0, 40_000]);
        assert_eq!(entries[0].length, Some(50_000), "it ends when the PC went away");
        assert_eq!(times(&entries[1].path), [0]);
    }

    #[test]
    fn pictures_go_into_a_folder_of_their_own() {
        let mut rig = Rig::new(RecordingFormat::Pictures, None);
        for step in 0..3 {
            rig.picture(step).unwrap();
        }
        let first = rig.entries()[0].path.clone();
        rig.desk.finish(rig.start + SECOND * 4).unwrap();
        rig.picture(5).unwrap();
        rig.desk.finish(rig.start + SECOND * 6).unwrap();
        let entries = rig.entries();
        assert_eq!((entries.len(), entries[0].what), (2, RecordedAs::Pictures));
        assert_eq!(fs::read_dir(&first).unwrap().count(), 3);
        let names: Vec<_> = fs::read_dir(&first)
            .unwrap()
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(names.iter().all(|name| rw_record::is_picture_name(name)), "{names:?}");
        assert_eq!(entries[0].length, Some(4000));
        assert!(entries[0].bytes > 1000);
    }

    #[test]
    fn single_pictures_become_a_film_if_the_pc_makes_no_videos() {
        if !probe().encode {
            return;
        }
        let mut rig = Rig::new(RecordingFormat::Mp4, None);
        for step in 0..4 {
            rig.picture(step).unwrap();
        }
        rig.desk.finish(rig.start + SECOND * 4).unwrap();
        assert_eq!(times(&rig.entries()[0].path), [0, 1000, 2000, 3000]);
    }

    #[test]
    fn what_should_be_encrypted_is_never_written_openly() {
        if !probe().encode {
            return;
        }
        let mut rig = Rig::new(RecordingFormat::Mp4, None);
        rig.desk.order.must_seal = true;
        assert!(rig.film(0, true).unwrap_err().contains("no password"));
        assert!(rig.entries().is_empty());
        rig.desk.retry = None;
        rig.desk.order.key = Some(RecordingKey::new("blue whale 7").unwrap());
        rig.film(1, true).unwrap();
        assert!(rig.entries()[0].is_sealed);
    }

    #[test]
    fn a_drive_that_is_nearly_full_is_left_alone() {
        let mut rig = Rig::new(RecordingFormat::Pictures, None);
        rig.picture(0).unwrap();
        rig.room.store(SPARE_ROOM - 1, Ordering::Relaxed);
        let now = rig.start + SECOND * 11;
        rig.desk.look_after(now);
        let tape = rig.desk.tape.lock().unwrap().clone();
        assert_eq!(tape.problem.as_deref(), Some("the drive for recordings is nearly full"));
        assert_eq!(tape.since, None);
        assert_eq!(rig.entries()[0].length, Some(11_000), "what there is can be watched");
        rig.picture(12).unwrap();
        assert_eq!(rig.entries().len(), 1);

        // It tries again by itself, even if nothing moves on the screen.
        rig.room.store(SPARE_ROOM, Ordering::Relaxed);
        rig.desk.look_after(Instant::now() + RETRY);
        assert_eq!(rig.asked(), 1);
        rig.picture(13).unwrap();
        let tape = rig.desk.tape.lock().unwrap().clone();
        assert!(tape.problem.is_none() && tape.since.is_some());
    }

    #[test]
    fn a_folder_that_is_missing_is_told_and_tried_again() {
        let mut rig = Rig::new(RecordingFormat::Pictures, None);
        let place = rig.folder.path().join("Recordings");
        // A file is where the folder should be.
        fs::write(&place, "").unwrap();
        assert!(rig.picture(0).is_err());
        assert!(rig.desk.tape.lock().unwrap().problem.is_some());
        fs::remove_file(&place).unwrap();
        rig.desk.look_after(Instant::now() + RETRY);
        rig.picture(1).unwrap();
        assert!(rig.desk.tape.lock().unwrap().problem.is_none());
    }
}
