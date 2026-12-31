//! Captures the screen once and turns it into what each console asked to see.

use std::{
    io,
    sync::{Arc, Condvar, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use rw_media::{
    AdaptiveEncoder, Frame, Grab, H264Encoder, H264Settings, MediaError, SETTLE_AFTER,
    ScreenSource, camera::Camera, h264, jpeg, scale::Scaler,
};
use rw_proto::{
    Codec, MediaPacket, MediaPayload, MonitorChoice, RecordOptions, ScreenState, StreamId,
    ViewOptions, WallOptions,
};
use tokio::{
    sync::{Notify, watch},
    task::spawn_blocking,
    time::sleep_until,
};

use crate::{ConsolePort, Platform};

/// How long to wait before trying again after capture fails.
const RETRY: Duration = Duration::from_secs(1);
const SLOWEST: Duration = Duration::from_secs(60);
const FASTEST: Duration = Duration::from_millis(33);
/// How often the student sees a new picture of themselves.
const PREVIEW: Duration = Duration::from_millis(100);
/// How soon to look again when the network is behind.
const ROOM_CHECK: Duration = Duration::from_millis(15);
/// Bits per second for video of one screen to one console.
const VIDEO: u32 = 6_000_000;

/// The latest thing seen on screen.
#[derive(Clone, Default)]
pub(crate) struct Shot {
    /// Goes up whenever the content changes, so a stream can tell whether it has
    /// already sent this one. Zero means that nothing has been captured yet.
    number: u64,
    content: Content,
    /// For how long altogether the screen hasn't changed.
    rested: Duration,
}

#[derive(Clone)]
enum Content {
    Picture(Arc<Frame>),
    State(ScreenState),
}

impl Default for Content {
    fn default() -> Self {
        Self::State(ScreenState::Unavailable)
    }
}

/// How often to capture. It can change while the capture thread is waiting.
#[derive(Default)]
struct Pace {
    interval: Mutex<Duration>,
    changed: Condvar,
}

impl Pace {
    fn set(&self, interval: Duration) {
        *self.interval.lock().unwrap_or_else(PoisonError::into_inner) = interval;
        self.changed.notify_all();
    }

    /// Waits until the interval has passed since the last capture was due, and returns when
    /// this one was. Windows wakes a thread up to 16 ms late. Counting from when it woke up
    /// would turn 15 pictures a second into 13.
    fn wait(&self, last: Instant) -> Instant {
        let mut interval = self.interval.lock().unwrap_or_else(PoisonError::into_inner);
        while let Some(left) = interval.checked_sub(last.elapsed()).filter(|d| !d.is_zero()) {
            interval =
                self.changed.wait_timeout(interval, left).unwrap_or_else(PoisonError::into_inner).0;
        }
        let due = last + *interval;
        // What took longer than that isn't caught up with.
        if due.elapsed() < *interval { due } else { Instant::now() }
    }
}

/// Captures one monitor choice on its own thread, for everyone watching it.
///
/// Ten viewers cost one capture. Dropping the hub and every stream that uses it
/// stops the thread and releases the screen.
pub(crate) struct Hub {
    shots: watch::Receiver<Shot>,
    pace: Arc<Pace>,
}

impl Hub {
    pub(crate) fn start(platform: Arc<dyn Platform>, choice: MonitorChoice) -> Self {
        let (publish, shots) = watch::channel(Shot::default());
        let pace = Arc::new(Pace::default());
        pace.set(RETRY);
        let thread_pace = Arc::clone(&pace);
        let spawned = thread::Builder::new()
            .name("rw-capture".into())
            .spawn(move || capture_loop(&*platform, choice, &publish, &thread_pace));
        if let Err(error) = spawned {
            // The hub then keeps reporting "unavailable", which is accurate.
            tracing::error!(%error, "could not start the capture thread");
        }
        Self { shots, pace }
    }

    pub(crate) fn shots(&self) -> watch::Receiver<Shot> {
        self.shots.clone()
    }

    pub(crate) fn set_interval(&self, interval: Duration) {
        self.pace.set(interval.clamp(FASTEST, SLOWEST));
    }
}

fn capture_loop(
    platform: &dyn Platform,
    choice: MonitorChoice,
    publish: &watch::Sender<Shot>,
    pace: &Pace,
) {
    let mut source: Option<Box<dyn ScreenSource>> = None;
    let mut due = Instant::now();
    while !publish.is_closed() {
        let began = Instant::now();
        let grabbed = match &mut source {
            Some(open) => open.next_frame(choice, Duration::from_millis(50)),
            None => match platform.open_screen() {
                Ok(open) => {
                    source = Some(open);
                    continue;
                }
                Err(error) => Err(error),
            },
        };
        let is_resting = matches!(grabbed, Ok(Grab::Unchanged));
        match grabbed {
            Ok(Grab::Frame(frame)) => publish_new(publish, Content::Picture(Arc::new(frame))),
            Ok(Grab::Unchanged) => {}
            Ok(Grab::Blocked(state)) => publish_state(publish, state),
            Err(error) => {
                tracing::debug!(%error, "capture failed; retrying");
                source = None;
                publish_state(publish, ScreenState::Unavailable);
                thread::sleep(RETRY);
            }
        }
        due = pace.wait(due);
        if is_resting {
            // Nothing that anyone has to wake up for.
            publish.send_if_modified(|shot| {
                shot.rested += began.elapsed();
                false
            });
        }
    }
}

/// Opens the camera and keeps looking, on a thread of its own. It is closed again as soon
/// as nobody wants the pictures any more. `report` hears why there aren't any, and `None`
/// once there are.
pub(crate) fn look_through_camera(
    platform: Arc<dyn Platform>,
    interval_ms: u32,
    mut report: impl FnMut(Option<String>) + Send + 'static,
) -> io::Result<watch::Receiver<Shot>> {
    let (publish, shots) = watch::channel(Shot::default());
    let every = Duration::from_millis(u64::from(interval_ms)).clamp(FASTEST, SLOWEST);
    thread::Builder::new()
        .name("rw-camera".into())
        .spawn(move || camera_loop(&*platform, every, &publish, &mut report))?;
    Ok(shots)
}

fn camera_loop(
    platform: &dyn Platform,
    every: Duration,
    publish: &watch::Sender<Shot>,
    report: &mut dyn FnMut(Option<String>),
) {
    let mut camera: Option<Box<dyn Camera>> = None;
    let mut told: Option<Option<String>> = None;
    let mut say = |now: Option<String>| {
        if told.as_ref() != Some(&now) {
            told = Some(now.clone());
            report(now);
        }
    };
    let (mut sent, mut shown) = (None::<Instant>, None::<Instant>);
    // Pictures come at the camera's own pace, which is never quite the wanted one.
    let is_due = |last: &Option<Instant>, every: Duration| {
        last.is_none_or(|last| last.elapsed() >= every / 10 * 9)
    };
    while !publish.is_closed() {
        let taken = match &mut camera {
            Some(open) => open.picture(),
            None => match platform.open_camera() {
                Ok(open) => {
                    camera = Some(open);
                    continue;
                }
                Err(error) => Err(error),
            },
        };
        match taken {
            // Nobody wants to be seen after the end.
            Ok(_) if publish.is_closed() => return,
            Ok(picture) => {
                say(None);
                if is_due(&shown, PREVIEW) {
                    shown = Some(Instant::now());
                    platform.show_camera(&picture);
                }
                if is_due(&sent, every) {
                    sent = Some(Instant::now());
                    publish_new(publish, Content::Picture(Arc::new(picture)));
                }
            }
            Err(error) => {
                tracing::info!(%error, "there is no picture from the camera");
                camera = None;
                say(Some(error.to_string()));
                publish_state(publish, ScreenState::Unavailable);
                thread::sleep(RETRY);
            }
        }
    }
}

fn publish_new(publish: &watch::Sender<Shot>, content: Content) {
    publish.send_modify(|shot| {
        shot.number += 1;
        shot.content = content;
    });
}

fn publish_state(publish: &watch::Sender<Shot>, state: ScreenState) {
    let known = {
        let shot = publish.borrow();
        shot.number > 0 && matches!(shot.content, Content::State(current) if current == state)
    };
    if !known {
        publish_new(publish, Content::State(state));
    }
}

/// Numbers one stream's packets, so the receiver notices when one is missing.
struct Packets {
    stream: StreamId,
    sequence: u32,
}

impl Packets {
    fn new(stream: StreamId) -> Self {
        Self { stream, sequence: 0 }
    }

    fn next(&mut self, width: u16, height: u16, payload: MediaPayload) -> MediaPacket {
        let sequence = self.sequence;
        self.sequence = sequence.wrapping_add(1);
        MediaPacket { stream: self.stream, sequence, width, height, payload }
    }
}

/// Sends the small pictures for the seating plan.
///
/// Every one is complete, so it never matters if some are skipped.
pub(crate) async fn wall(
    options: WallOptions,
    shots: watch::Receiver<Shot>,
    port: Arc<dyn ConsolePort>,
    refresh: Arc<Notify>,
) {
    let limits = box_for(options.max_width, options.max_height);
    let interval = Duration::from_millis(u64::from(options.interval_ms));
    let encode = move |scaler: &mut Scaler, frame: &Frame, _: Want, _: Duration| {
        let small = scaler.fit(frame, limits.0, limits.1)?;
        let picture = MediaPayload::Picture(jpeg::encode(small, options.quality)?);
        Ok(Some((small.width as u16, small.height as u16, picture)))
    };
    let kind = Kind { id: options.stream, every: interval, is_record: false };
    stream(kind, shots, port, refresh, Scaler::default(), encode).await;
}

/// Sends one student's full view as changes on top of the previous picture, or as
/// video while a lot is moving.
pub(crate) async fn view(
    options: ViewOptions,
    shots: watch::Receiver<Shot>,
    port: Arc<dyn ConsolePort>,
    refresh: Arc<Notify>,
) {
    let limits = box_for(options.max_width, options.max_height);
    let interval = Duration::from_secs(1) / u32::from(options.max_fps.max(1));
    let mut encoder = AdaptiveEncoder::new(options.quality);
    let settings = H264Settings { bitrate: VIDEO, frame_rate: u32::from(options.max_fps.max(1)) };
    encoder.set_video(plays_video(options.codec).await.then_some(settings));
    let tools = (Scaler::default(), encoder);
    let encode = move |tools: &mut (Scaler, AdaptiveEncoder), frame: &Frame, want, rested| {
        let (scaler, encoder) = tools;
        let fitted = scaler.fit(frame, limits.0, limits.1)?;
        let payload = match want {
            Want::Sharp => encoder.settle(fitted)?,
            want => encoder.encode(fitted, rested, want == Want::Full)?,
        };
        Ok(payload.map(|payload| (fitted.width as u16, fitted.height as u16, payload)))
    };
    let kind = Kind { id: options.stream, every: interval, is_record: false };
    stream(kind, shots, port, refresh, tools, encode).await;
}

/// Sends one screen for a recording: as video, or as complete pictures if this PC can't
/// make any. Nothing is sent while nothing changes.
pub(crate) async fn record(
    options: RecordOptions,
    shots: watch::Receiver<Shot>,
    port: Arc<dyn ConsolePort>,
    refresh: Arc<Notify>,
) {
    let limits = box_for(options.max_width, options.max_height);
    let every = Duration::from_millis(u64::from(options.interval_ms));
    let video = plays_video(options.codec).await;
    let tools = (Scaler::default(), video.then(|| H264Encoder::for_recording(options.quality)));
    let encode = move |tools: &mut (Scaler, Option<H264Encoder>), frame: &Frame, want, _| {
        let (scaler, encoder) = tools;
        if want == Want::Sharp {
            // Every picture is as sharp as wanted already.
            return Ok(None);
        }
        let fitted = scaler.fit(frame, limits.0, limits.1)?;
        let payload = match encoder {
            Some(encoder) => encoder.encode(fitted, want == Want::Full)?,
            None => Some(MediaPayload::Picture(jpeg::encode(fitted, options.quality)?)),
        };
        Ok(payload.map(|payload| (fitted.width as u16, fitted.height as u16, payload)))
    };
    let kind = Kind { id: options.stream, every, is_record: true };
    stream(kind, shots, port, refresh, tools, encode).await;
}

/// Whether this PC can send video to someone who can play it. Finding out for the
/// first time takes a moment.
async fn plays_video(codec: Codec) -> bool {
    codec == Codec::H264 && spawn_blocking(|| h264::probe().encode).await.unwrap_or(false)
}

/// What a stream needs next.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Want {
    Changes,
    /// The console has nothing to build on.
    Full,
    /// A video has stopped moving, so its last picture is sent once more, sharp.
    Sharp,
}

/// A console asking for a picture of no size gets a tiny one instead of an error.
fn box_for(width: u16, height: u16) -> (u32, u32) {
    (u32::from(width).max(16), u32::from(height).max(16))
}

struct Kind {
    id: StreamId,
    every: Duration,
    /// What isn't captured, such as a sign-in screen, is black in a recording. Otherwise
    /// it would claim that the last picture was still there.
    is_record: bool,
}

type Encoded = Result<Option<(u16, u16, MediaPayload)>, MediaError>;

/// The loop all streams share: wait for something new, but not longer
/// than the network is behind, encode away from the async threads, send. `encode`
/// also hears for how long the screen rested since the picture before.
async fn stream<T: Send + 'static>(
    Kind { id, every, is_record }: Kind,
    mut shots: watch::Receiver<Shot>,
    port: Arc<dyn ConsolePort>,
    refresh: Arc<Notify>,
    tools: T,
    encode: impl Fn(&mut T, &Frame, Want, Duration) -> Encoded + Clone + Send + 'static,
) {
    let mut packets = Packets::new(id);
    let mut tools = Some(tools);
    let mut sent = None;
    let mut rested_before = Duration::ZERO;
    let mut want = Want::Full;
    let mut settle_at: Option<Instant> = None;
    let mut size = None;
    // Captures come at the same pace, but never to the millisecond. A little less
    // than a whole interval keeps a picture that is slightly early from being
    // passed over.
    let gap = every.clamp(FASTEST, SLOWEST) / 10 * 9;
    let mut next = Instant::now();
    loop {
        tokio::select! {
            () = sleep_until(next.into()) => {}
            () = refresh.notified() => {
                sent = None;
                want = Want::Full;
            }
        }
        if !port.has_room() {
            next = Instant::now() + ROOM_CHECK;
            continue;
        }
        let shot = shots.borrow_and_update().clone();
        // Capture needs a moment to start. Saying "unavailable" meanwhile would be
        // wrong, unless its thread never got going.
        let starting = shot.number == 0 && shots.has_changed().is_ok();
        if starting || sent == Some(shot.number) {
            let settling = settle_at.unwrap_or_else(Instant::now);
            tokio::select! {
                Ok(()) = shots.changed() => {}
                () = sleep_until(settling.into()), if settle_at.is_some() => {
                    sent = None;
                    want = Want::Sharp;
                }
                // Without a capture thread this is all that can still happen.
                () = refresh.notified() => {
                    sent = None;
                    want = Want::Full;
                }
            }
            continue;
        }
        // Waking up late doesn't put off the picture after this one.
        next = (next + gap).max(Instant::now());
        let rested = shot.rested.saturating_sub(rested_before);
        rested_before = shot.rested;
        let content = match (shot.content, size.filter(|_| is_record)) {
            (Content::State(state), Some((width, height))) => {
                let black = Frame::filled(width, height, [0, 0, 0, 255]);
                black.map_or(Content::State(state), |frame| Content::Picture(Arc::new(frame)))
            }
            (content, _) => content,
        };
        let packet = match content {
            Content::State(state) => Some(packets.next(0, 0, MediaPayload::State(state))),
            Content::Picture(frame) => {
                size = Some(frame.size());
                let Some(mut own) = tools.take() else { return };
                let encode = encode.clone();
                let work = spawn_blocking(move || {
                    let result = encode(&mut own, &frame, want, rested);
                    (own, result)
                });
                let Ok((own, result)) = work.await else {
                    return;
                };
                tools = Some(own);
                match result {
                    Ok(encoded) => encoded.map(|(w, h, payload)| packets.next(w, h, payload)),
                    Err(error) => {
                        tracing::warn!(%error, "a picture could not be encoded");
                        want = Want::Full;
                        settle_at = None;
                        continue;
                    }
                }
            }
        };
        sent = Some(shot.number);
        let Some(packet) = packet else {
            want = Want::Changes;
            continue;
        };
        let is_video = matches!(packet.payload, MediaPayload::H264 { .. });
        settle_at = is_video.then(|| Instant::now() + SETTLE_AFTER);
        // If this packet is lost, what follows can't build on it.
        let is_state = matches!(packet.payload, MediaPayload::State(_));
        want = if port.send_media(packet) && !is_state { Want::Changes } else { Want::Full };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_faster_pace_wakes_a_waiting_capture_thread() {
        let pace = Arc::new(Pace::default());
        pace.set(Duration::from_secs(30));
        let waiter = {
            let pace = Arc::clone(&pace);
            thread::spawn(move || {
                let began = Instant::now();
                pace.wait(began);
                began.elapsed()
            })
        };
        thread::sleep(Duration::from_millis(50));
        pace.set(Duration::from_millis(60));
        assert!(waiter.join().unwrap() < Duration::from_secs(5));
    }

    #[test]
    fn waking_up_late_does_not_add_up() {
        const EVERY: Duration = Duration::from_millis(20);
        let pace = Pace::default();
        pace.set(EVERY);
        let twelve = || {
            let began = Instant::now();
            (0..12).fold(began, |due, _| pace.wait(due));
            began.elapsed()
        };
        // Late each time, it would take 375 ms. A busy PC may stop for a moment, but not always.
        let best = (0..10).map(|_| twelve()).min().unwrap();
        assert!((EVERY * 12..Duration::from_millis(300)).contains(&best), "{best:?}");

        // After a break it goes on at the same pace, without catching up.
        let due = pace.wait(Instant::now() - Duration::from_secs(5));
        assert!(due.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn repeated_states_are_published_once() {
        let (publish, shots) = watch::channel(Shot::default());
        publish_state(&publish, ScreenState::Protected);
        publish_state(&publish, ScreenState::Protected);
        assert_eq!(shots.borrow().number, 1);
        publish_state(&publish, ScreenState::Unavailable);
        assert_eq!(shots.borrow().number, 2);
    }

    #[test]
    fn a_failed_first_capture_is_reported() {
        let (publish, shots) = watch::channel(Shot::default());
        publish_state(&publish, ScreenState::Unavailable);
        assert_eq!(shots.borrow().number, 1, "zero would look like it is still starting");
    }
}
