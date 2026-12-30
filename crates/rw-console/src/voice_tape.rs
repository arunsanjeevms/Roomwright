//! Writes a conversation into a file, on a thread of its own.

use std::{
    io,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel},
    },
    thread,
    time::Instant,
};

use rw_media::voice::{Moment, RATE, SAMPLES};
use rw_record::{FilmFile, Pair, SoundWriter};
use rw_store::RecordedAs;

use crate::recorder::{Changed, Mark, Order, ROOM_CHECK, TICK, Tape, explain, moment};

/// Moments that may wait for the drive: ten seconds.
const WAITING: usize = 250;

/// The way to the file. Dropping it finishes the recording.
pub(crate) struct VoiceTape {
    moments: SyncSender<Vec<Pair>>,
    tape: Arc<Mutex<Tape>>,
}

impl VoiceTape {
    /// `changed` is called when the file has begun, when it has ended, and when something
    /// went wrong. `whole` is held until everything is on the drive.
    pub(crate) fn start(order: Order, changed: Changed, whole: Arc<()>) -> io::Result<Self> {
        let (moments, inbox) = sync_channel(WAITING);
        let tape = Arc::<Mutex<Tape>>::default();
        let desk = Desk { order, tape: Arc::clone(&tape) };
        thread::Builder::new().name("rw-voices".into()).spawn(move || {
            if let Err(problem) = desk.write(&inbox, &changed) {
                tracing::warn!(problem, "a conversation is not being recorded");
                desk.change(|tape| tape.problem = Some(problem));
            }
            desk.change(|tape| tape.since = None);
            changed();
            drop(whole);
        })?;
        Ok(Self { moments, tape })
    }

    /// Never waits.
    pub(crate) fn add(&self, teacher: &Moment, student: &Moment) {
        let pairs = (0..SAMPLES).map(|at| [teacher[at], student[at]]).collect();
        if let Err(TrySendError::Full(_)) = self.moments.try_send(pairs) {
            tracing::warn!("a moment was not recorded, because the drive is too slow");
        }
    }

    pub(crate) fn tape(&self) -> Tape {
        self.tape.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

struct Desk {
    order: Order,
    tape: Arc<Mutex<Tape>>,
}

impl Desk {
    fn change(&self, change: impl FnOnce(&mut Tape)) {
        change(&mut self.tape.lock().unwrap_or_else(PoisonError::into_inner));
    }

    fn write(&self, inbox: &Receiver<Vec<Pair>>, changed: &Changed) -> Result<(), String> {
        let began = Instant::now();
        let (path, file) = self.order.create(began, ".wav")?;
        let writer = SoundWriter::new(file, RATE, &self.order.title());
        let mut writer = writer.map_err(|error| explain(&error))?;
        let mark = self.order.enter(path, RecordedAs::Voices, began)?;
        self.change(|tape| tape.since = Some(moment(began)));
        changed();
        let written = self.take(inbox, &mut writer);
        // Whatever happened, what is there so far can be heard.
        self.finish(writer, &mark)?;
        written
    }

    fn take(
        &self,
        inbox: &Receiver<Vec<Pair>>,
        writer: &mut SoundWriter<FilmFile>,
    ) -> Result<(), String> {
        let (mut flushed, mut checked) = (Instant::now(), Instant::now());
        loop {
            match inbox.recv_timeout(TICK) {
                Ok(moment) => writer.add(&moment).map_err(|error| explain(&error))?,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            if flushed.elapsed() >= TICK {
                flushed = Instant::now();
                writer.flush().map_err(|error| explain(&error))?;
                let bytes = writer.length();
                self.change(|tape| tape.bytes = bytes);
            }
            if checked.elapsed() >= ROOM_CHECK {
                checked = Instant::now();
                self.order.check_room()?;
            }
        }
    }

    fn finish(&self, writer: SoundWriter<FilmFile>, mark: &Mark) -> Result<(), String> {
        let (length, bytes) = (writer.time().max(1), writer.length());
        writer.finish().map_err(|error| explain(&error))?;
        self.order.index.finish(mark.id, length, bytes).map_err(|error| error.to_string())
    }
}
