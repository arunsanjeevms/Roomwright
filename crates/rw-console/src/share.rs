//! Shows one screen to many students.
//!
//! The screen is captured and encoded once, and everyone gets the same packets. A
//! student who misses one is out of step: the changes that follow mean nothing to
//! them until they get a complete picture. Nobody else has to wait for that.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use bytes::Bytes;
use rw_link::{LinkSender, SendError};
use rw_media::{
    AdaptiveEncoder, CaptureError, Frame, Grab, H264Settings, SETTLE_AFTER, Scaler, ScreenSource,
    jpeg,
};
use rw_proto::{
    Capabilities, Codec, MediaPacket, MediaPayload, MonitorChoice, PublicKey, ScreenState,
    ShareOptions, StreamId, ToStudent, ViewOptions, encode, frame::Channel,
};
use serde::{Deserialize, Serialize};

/// Shared pictures are never larger than this.
const LARGEST: (u32, u32) = (1920, 1200);
const QUALITY: u8 = 80;
const FRAME_RATE: u32 = 20;
/// How long to wait for something to change before looking after the students.
const WAIT: Duration = Duration::from_millis(50);
const RETRY: Duration = Duration::from_secs(1);
/// Complete pictures for those who are out of step come no closer than this.
const HELP_PAUSE: Duration = Duration::from_millis(300);
/// A video can only be joined at a key frame, which everyone gets. They are large.
const KEY_PAUSE: Duration = Duration::from_secs(2);
/// What a video may take from the teacher's network connection, in bits a second,
/// for all students together.
const VIDEO_FOR_ALL: u32 = 100_000_000;

/// Opens the screen of this PC, again after every failure.
pub type OpenScreen = Arc<dyn Fn() -> Result<Box<dyn ScreenSource>, CaptureError> + Send + Sync>;

/// Whose screen to show.
#[derive(Clone)]
pub enum ShareSource {
    /// This PC's.
    Own { open: OpenScreen, monitor: MonitorChoice },
    /// `name` is what the others are told about whose screen it is.
    Student { pc: PublicKey, monitor: MonitorChoice, name: String },
}

impl ShareSource {
    /// The student whose screen it is.
    pub fn student(&self) -> Option<PublicKey> {
        match self {
            Self::Own { .. } => None,
            Self::Student { pc, .. } => Some(*pc),
        }
    }
}

/// How a shared screen appears on the students' PCs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShareLook {
    /// Covers the main monitor. Otherwise it is a window.
    pub full_screen: bool,
    pub can_close: bool,
    pub can_save: bool,
    /// Keyboards and mice rest meanwhile.
    pub lock_input: bool,
}

impl ShareLook {
    /// Whether students can't go on with their work until it ends.
    pub fn holds_students(&self) -> bool {
        self.lock_input || (self.full_screen && !self.can_close)
    }
}

impl Default for ShareLook {
    fn default() -> Self {
        Self { full_screen: true, can_close: false, can_save: true, lock_input: false }
    }
}

/// How far a shared screen has got with one student.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seat {
    /// The PC isn't connected, or hasn't answered yet. It gets the screen as soon
    /// as it does.
    Waiting,
    Watching,
    /// The student has closed it.
    Closed,
    /// The PC didn't want to show it.
    Refused,
}

/// What is on show at the moment.
#[derive(Clone)]
pub struct Sharing {
    pub source: ShareSource,
    pub look: ShareLook,
    pub seats: HashMap<PublicKey, Seat>,
    /// The student who may use the teacher's screen.
    pub control: Option<PublicKey>,
}

struct Viewer {
    seat: Seat,
    /// The latest time that the PC was asked to show the screen. What is said about
    /// older ones no longer counts.
    offer: u32,
    /// The connection to send to, while they watch.
    link: Option<(u64, LinkSender)>,
    can_play: bool,
    in_step: bool,
}

#[derive(Default)]
struct Crowd {
    ended: bool,
    offers: u32,
    viewers: HashMap<PublicKey, Viewer>,
}

/// Everyone who should see the screen. The capturing thread and the core share it,
/// so that the thread needs nothing else from the core.
#[derive(Clone, Default)]
pub(crate) struct Audience(Arc<Mutex<Crowd>>);

/// What the students need from the encoder.
struct Needs {
    video: Option<H264Settings>,
    /// Someone can't go on without a complete picture.
    complete: bool,
}

impl Viewer {
    fn new() -> Self {
        Self { seat: Seat::Waiting, offer: 0, link: None, can_play: false, in_step: false }
    }

    fn stand_up(&mut self, seat: Seat) {
        *self = Self { seat, offer: self.offer, ..Self::new() };
    }

    fn is_late(&self) -> bool {
        !self.in_step && self.link.as_ref().is_some_and(|(_, link)| link.has_room(Channel::Media))
    }

    fn send(&mut self, bytes: &Bytes) -> bool {
        let Some((_, link)) = &self.link else { return false };
        match link.try_send(Channel::Media, bytes.clone()) {
            Ok(()) => true,
            Err(SendError::Closed) => {
                self.link = None;
                false
            }
            // They are still busy with the last one.
            Err(_) => false,
        }
    }
}

impl Audience {
    fn new(pcs: impl IntoIterator<Item = PublicKey>) -> Self {
        let viewers = pcs.into_iter().map(|pc| (pc, Viewer::new())).collect();
        Self(Arc::new(Mutex::new(Crowd { viewers, ..Crowd::default() })))
    }

    fn crowd(&self) -> MutexGuard<'_, Crowd> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn seats(&self) -> HashMap<PublicKey, Seat> {
        self.crowd().viewers.iter().map(|(pc, viewer)| (*pc, viewer.seat)).collect()
    }

    pub(crate) fn seat(&self, pc: &PublicKey) -> Option<Seat> {
        self.crowd().viewers.get(pc).map(|viewer| viewer.seat)
    }

    /// The PC is about to be asked. Returns the number for that.
    fn offer(&self, pc: &PublicKey) -> u32 {
        let mut crowd = self.crowd();
        crowd.offers += 1;
        let offer = crowd.offers;
        if let Some(viewer) = crowd.viewers.get_mut(pc) {
            viewer.offer = offer;
        }
        offer
    }

    /// The student has closed what this offer had opened, or the PC refused it. Returns
    /// whether that is news.
    pub(crate) fn leave_seat(&self, pc: &PublicKey, offer: u32, seat: Seat) -> bool {
        let mut crowd = self.crowd();
        let viewer = crowd.viewers.get_mut(pc);
        let Some(viewer) = viewer.filter(|viewer| viewer.offer == offer) else { return false };
        let is_news = viewer.seat != seat;
        viewer.stand_up(seat);
        is_news
    }

    pub(crate) fn add(&self, pc: PublicKey) {
        self.crowd().viewers.insert(pc, Viewer::new());
    }

    pub(crate) fn remove(&self, pc: &PublicKey) {
        self.crowd().viewers.remove(pc);
    }

    /// The PC has opened its window, so pictures can come, unless the student has closed
    /// it already.
    pub(crate) fn take_seat(
        &self,
        (pc, offer): (&PublicKey, u32),
        connection: u64,
        link: LinkSender,
        can: Capabilities,
    ) {
        if let Some(viewer) = self.crowd().viewers.get_mut(pc)
            && viewer.offer == offer
            && viewer.seat != Seat::Closed
        {
            let is_new = viewer.link.as_ref().is_none_or(|(old, _)| *old != connection);
            viewer.seat = Seat::Watching;
            viewer.in_step &= !is_new;
            viewer.link = Some((connection, link));
            viewer.can_play = can.h264_decode;
        }
    }

    /// The connection has ended. A newer one may have come before that.
    pub(crate) fn leave(&self, pc: &PublicKey, connection: u64) -> bool {
        let mut crowd = self.crowd();
        let Some(viewer) = crowd.viewers.get_mut(pc) else { return false };
        if viewer.seat != Seat::Watching
            || viewer.link.as_ref().is_some_and(|(newer, _)| *newer != connection)
        {
            return false;
        }
        viewer.stand_up(Seat::Waiting);
        true
    }

    /// This student has missed something.
    pub(crate) fn fell_behind(&self, pc: &PublicKey) {
        if let Some(viewer) = self.crowd().viewers.get_mut(pc) {
            viewer.in_step = false;
        }
    }

    pub(crate) fn end(&self) {
        let mut crowd = self.crowd();
        crowd.ended = true;
        crowd.viewers.clear();
    }

    fn has_ended(&self) -> bool {
        self.crowd().ended
    }

    /// `None` while nobody is watching.
    fn needs(&self) -> Option<Needs> {
        let crowd = self.crowd();
        let watching = || crowd.viewers.values().filter(|viewer| viewer.link.is_some());
        let count = u32::try_from(watching().count()).unwrap_or(u32::MAX);
        if count == 0 {
            return None;
        }
        let can_play = watching().all(|viewer| viewer.can_play);
        Some(Needs {
            video: can_play
                .then(|| H264Settings { bitrate: bitrate(count), frame_rate: FRAME_RATE }),
            complete: watching().any(Viewer::is_late),
        })
    }

    fn everyone_can_play(&self) -> bool {
        self.crowd().viewers.values().all(|viewer| viewer.link.is_none() || viewer.can_play)
    }

    /// Whether someone who watches is out of step.
    pub(crate) fn is_behind(&self) -> bool {
        self.crowd().viewers.values().any(|viewer| viewer.link.is_some() && !viewer.in_step)
    }

    /// Sends the next packet of the stream to everyone it makes sense to.
    fn send(&self, packet: MediaPacket) {
        let stands_alone = matches!(
            packet.payload,
            MediaPayload::Picture(_) | MediaPayload::H264 { key: true, .. }
        );
        let is_state = matches!(packet.payload, MediaPayload::State(_));
        let Some(bytes) = in_bytes(packet) else { return };
        for viewer in self.crowd().viewers.values_mut() {
            if viewer.in_step || stands_alone {
                viewer.in_step = viewer.send(&bytes);
            } else if is_state {
                viewer.send(&bytes);
            }
        }
    }

    /// Sends a complete picture to those who are out of step, and to nobody else.
    fn help(&self, picture: MediaPacket) {
        let Some(bytes) = in_bytes(picture) else { return };
        for viewer in self.crowd().viewers.values_mut().filter(|viewer| viewer.is_late()) {
            viewer.in_step = viewer.send(&bytes);
        }
    }
}

/// The same bytes go to everyone. Only their encryption differs.
fn in_bytes(packet: MediaPacket) -> Option<Bytes> {
    let bytes = encode(&ToStudent::Media(packet));
    bytes
        .inspect_err(|error| tracing::error!(%error, "a shared picture is lost"))
        .ok()
        .map(Bytes::from)
}

/// The more students, the less each of them gets. It changes in large steps,
/// because every change interrupts the video.
fn bitrate(students: u32) -> u32 {
    let places = [8, 16, 32, 64].into_iter().find(|places| students <= *places).unwrap_or(128);
    (VIDEO_FOR_ALL / places).clamp(1_000_000, 8_000_000)
}

/// A screen on show, as the core keeps it.
pub(crate) struct Show {
    pub(crate) source: ShareSource,
    pub(crate) look: ShareLook,
    pub(crate) stream: StreamId,
    pub(crate) control: Option<PublicKey>,
    pub(crate) audience: Audience,
    pub(crate) relay: Relay,
}

/// What passing on a student's stream needs to remember.
#[derive(Default)]
pub(crate) struct Relay {
    /// What that student was asked to send.
    pub(crate) codec: Option<Codec>,
    last_sequence: Option<u32>,
    /// Someone is seeing to it that everyone gets back into step.
    pub(crate) catching_up: bool,
}

impl Show {
    pub(crate) fn new(
        source: ShareSource,
        look: ShareLook,
        to: impl IntoIterator<Item = PublicKey>,
        stream: StreamId,
    ) -> Self {
        let own = source.student();
        let audience = Audience::new(to.into_iter().filter(|pc| Some(*pc) != own));
        Self { source, look, stream, control: None, audience, relay: Relay::default() }
    }

    /// Starts capturing, if it is this PC's own screen.
    pub(crate) fn begin(&self) -> std::io::Result<()> {
        let ShareSource::Own { open, monitor } = &self.source else { return Ok(()) };
        let (open, monitor) = (Arc::clone(open), *monitor);
        let (stream, audience) = (self.stream, self.audience.clone());
        thread::Builder::new()
            .name("rw-share".into())
            .spawn(move || Capture::new(stream, audience).run(&open, monitor))
            .map(drop)
    }

    /// What to ask of a student who should see it. Every time counts.
    pub(crate) fn offer(&self, pc: &PublicKey) -> ShareOptions {
        let controls = self.control == Some(*pc);
        ShareOptions {
            offer: self.audience.offer(pc),
            stream: self.stream,
            whose: match &self.source {
                ShareSource::Own { .. } => None,
                ShareSource::Student { name, .. } => Some(name.clone()),
            },
            full_screen: self.look.full_screen,
            can_close: self.look.can_close,
            can_save: self.look.can_save,
            lock_input: self.look.lock_input && !controls,
            can_control: controls,
        }
    }

    /// What to ask of the student whose screen it is.
    pub(crate) fn view(&self, monitor: MonitorChoice, codec: Codec) -> ViewOptions {
        ViewOptions {
            stream: self.stream,
            monitor,
            max_fps: FRAME_RATE as u8,
            max_width: LARGEST.0 as u16,
            max_height: LARGEST.1 as u16,
            quality: QUALITY,
            codec,
            for_class: true,
        }
    }

    /// Passes on a packet from the student whose screen it is. Returns whether
    /// someone is out of step after it.
    pub(crate) fn pass_on(&mut self, packet: MediaPacket) -> bool {
        self.relay.last_sequence = Some(packet.sequence);
        self.audience.send(packet);
        self.audience.is_behind()
    }

    /// The student whose screen it is has gone, and the picture must not look live.
    pub(crate) fn source_left(&mut self) {
        if let Some(last) = self.relay.last_sequence {
            let payload = MediaPayload::State(ScreenState::Unavailable);
            let (stream, sequence) = (self.stream, last.wrapping_add(1));
            self.audience.send(MediaPacket { stream, sequence, width: 0, height: 0, payload });
        }
    }

    /// H.264 only if the student can make it and everyone else can play it.
    pub(crate) fn best_codec(&self, source: Capabilities) -> Codec {
        let video = source.h264_encode && self.audience.everyone_can_play();
        if video { Codec::H264 } else { Codec::Jpeg }
    }
}

/// Captures this PC's screen for everyone who watches it.
struct Capture {
    stream: StreamId,
    audience: Audience,
    scaler: Scaler,
    encoder: AdaptiveEncoder,
    sequence: u32,
    /// What everyone in step sees now, in the size it is sent.
    last: Option<Frame>,
    /// Why there is no picture, once that has been said.
    paused: Option<ScreenState>,
    moved: Instant,
    /// For how long nothing has changed since the last picture.
    rested: Duration,
    helped: Option<Instant>,
    key: Option<Instant>,
}

impl Capture {
    fn new(stream: StreamId, audience: Audience) -> Self {
        Self {
            stream,
            audience,
            scaler: Scaler::new(),
            encoder: AdaptiveEncoder::new(QUALITY),
            sequence: 0,
            last: None,
            paused: None,
            moved: Instant::now(),
            rested: Duration::ZERO,
            helped: None,
            key: None,
        }
    }

    /// Runs until the audience is told that it's over.
    fn run(mut self, open: &OpenScreen, monitor: MonitorChoice) {
        let pace = Duration::from_secs(1) / FRAME_RATE;
        let mut source: Option<Box<dyn ScreenSource>> = None;
        while !self.audience.has_ended() {
            let began = Instant::now();
            let Some(needs) = self.audience.needs() else {
                thread::sleep(WAIT);
                continue;
            };
            self.encoder.set_video(needs.video);
            let grabbed = match &mut source {
                Some(source) => source.next_frame(monitor, WAIT),
                None => match open() {
                    Ok(opened) => {
                        source = Some(opened);
                        continue;
                    }
                    Err(error) => Err(error),
                },
            };
            let is_resting = matches!(grabbed, Ok(Grab::Unchanged));
            match grabbed {
                Ok(Grab::Frame(frame)) => self.show(&frame, needs.complete),
                Ok(Grab::Unchanged) => self.rest(),
                Ok(Grab::Blocked(state)) => self.pause(state),
                Err(error) => {
                    tracing::debug!(%error, "capture failed; retrying");
                    source = None;
                    self.pause(ScreenState::Unavailable);
                    thread::sleep(RETRY);
                }
            }
            self.help();
            thread::sleep(pace.saturating_sub(began.elapsed()));
            if is_resting {
                self.rested += began.elapsed();
            }
        }
    }

    fn show(&mut self, frame: &Frame, someone_is_late: bool) {
        let now = Instant::now();
        let rested = std::mem::take(&mut self.rested);
        let has_paused = self.paused.take().is_some();
        let key_is_due = self.key.is_none_or(|key| now.duration_since(key) >= KEY_PAUSE);
        // Without video, those who are late are helped one by one.
        let key = self.encoder.is_video() && someone_is_late && key_is_due;
        let result = self.scaler.fit(frame, LARGEST.0, LARGEST.1).and_then(|fitted| {
            let payload = self.encoder.encode(fitted, rested, key || has_paused)?;
            match &mut self.last {
                Some(last) => {
                    (last.width, last.height) = fitted.size();
                    last.pixels.clone_from(&fitted.pixels);
                }
                None => self.last = Some(fitted.clone()),
            }
            Ok(payload)
        });
        match result {
            Ok(Some(payload)) => {
                self.moved = now;
                self.send(payload);
            }
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "a picture could not be shared"),
        }
    }

    /// Nothing moves. What was a video until now deserves a sharp last picture.
    fn rest(&mut self) {
        if self.encoder.is_video()
            && self.moved.elapsed() >= SETTLE_AFTER
            && let Some(last) = &self.last
        {
            match self.encoder.settle(last) {
                Ok(payload) => payload.into_iter().for_each(|payload| self.send(payload)),
                Err(error) => tracing::warn!(%error, "a picture could not be shared"),
            }
        }
    }

    fn pause(&mut self, state: ScreenState) {
        if self.paused.replace(state) != Some(state) {
            self.last = None;
            self.send(MediaPayload::State(state));
        }
    }

    fn send(&mut self, payload: MediaPayload) {
        if matches!(payload, MediaPayload::H264 { key: true, .. }) {
            self.key = Some(Instant::now());
        }
        let packet = self.packet(self.sequence, payload);
        self.sequence = self.sequence.wrapping_add(1);
        self.audience.send(packet);
    }

    fn packet(&self, sequence: u32, payload: MediaPayload) -> MediaPacket {
        let (width, height) = self.last.as_ref().map_or((0, 0), Frame::size);
        MediaPacket {
            stream: self.stream,
            sequence,
            width: width as u16,
            height: height as u16,
            payload,
        }
    }

    /// Gives those who are out of step a picture that the next tiles go on from.
    fn help(&mut self) {
        if self.encoder.is_video()
            || self.helped.is_some_and(|helped| helped.elapsed() < HELP_PAUSE)
            || !self.audience.needs().is_some_and(|needs| needs.complete)
        {
            return;
        }
        let payload = match (&self.last, self.paused) {
            (_, Some(state)) => MediaPayload::State(state),
            (Some(last), None) => match jpeg::encode(last, QUALITY) {
                Ok(jpeg) => MediaPayload::Picture(jpeg),
                Err(error) => return tracing::warn!(%error, "a picture could not be shared"),
            },
            (None, None) => return,
        };
        self.helped = Some(Instant::now());
        self.audience.help(self.packet(self.sequence.wrapping_sub(1), payload));
    }
}

#[cfg(test)]
mod tests {
    use rw_link::{Identity, LinkOptions, accept, connect, start};
    use tokio::{io::duplex, join};

    use super::*;

    /// A connection that leads nowhere.
    async fn link() -> LinkSender {
        let (teacher, student) = (Identity::generate().unwrap(), Identity::generate().unwrap());
        let (here, there) = duplex(1024);
        let (here, _) = join!(connect(here, &teacher, None), accept(there, &student));
        start(here.unwrap(), LinkOptions::default()).0
    }

    fn screen_of(pc: PublicKey) -> ShareSource {
        ShareSource::Student { pc, monitor: MonitorChoice::Primary, name: "Amira".into() }
    }

    #[test]
    fn many_students_share_what_the_network_can_carry() {
        assert_eq!(bitrate(1), 8_000_000);
        assert_eq!(bitrate(20), 3_125_000);
        assert_eq!(bitrate(20), bitrate(32), "one more student doesn't interrupt the video");
        assert_eq!(bitrate(1_000), 1_000_000);
    }

    #[test]
    fn nobody_is_shown_their_own_screen() {
        let (a, b) = (PublicKey([1; 32]), PublicKey([2; 32]));
        let show = Show::new(screen_of(a), ShareLook::default(), [a, b], StreamId(1000));
        assert_eq!(show.audience.seats(), HashMap::from([(b, Seat::Waiting)]));
    }

    #[test]
    fn whoever_uses_the_screen_is_not_locked() {
        let (a, b) = (PublicKey([1; 32]), PublicKey([2; 32]));
        let look = ShareLook { lock_input: true, ..ShareLook::default() };
        let mut show = Show::new(screen_of(PublicKey([3; 32])), look, [a, b], StreamId(1000));
        show.control = Some(a);
        let offers = [a, b].map(|pc| show.offer(&pc));
        let locks = offers.map(|offer| (offer.lock_input, offer.can_control));
        assert_eq!(locks, [(false, true), (true, false)]);
    }

    #[tokio::test]
    async fn only_the_latest_offer_counts() {
        let pc = PublicKey([1; 32]);
        let source = screen_of(PublicKey([3; 32]));
        let show = Show::new(source, ShareLook::default(), [pc], StreamId(1000));
        let (link, can) = (link().await, Capabilities::default());
        let audience = &show.audience;
        let seat = || audience.seat(&pc).unwrap();
        let opens = |offer| audience.take_seat((&pc, offer), 7, link.clone(), can);
        let first = show.offer(&pc).offer;
        // The answer comes after the student has closed the screen.
        assert!(audience.leave_seat(&pc, first, Seat::Closed));
        opens(first);
        assert_eq!(seat(), Seat::Closed);

        // The teacher shows it again, and nothing from before gets in the way.
        audience.add(pc);
        let second = show.offer(&pc).offer;
        opens(first);
        assert!(seat() == Seat::Waiting && !audience.leave_seat(&pc, first, Seat::Closed));
        opens(second);
        assert_eq!(seat(), Seat::Watching);

        // It is about to appear in another way when the student closes it, so it comes
        // back in a moment.
        let third = show.offer(&pc).offer;
        assert!(!audience.leave_seat(&pc, second, Seat::Closed) && seat() == Seat::Watching);
        opens(third);
        assert_eq!(seat(), Seat::Watching);

        // The next connection has asked already when the old one ends.
        let fourth = show.offer(&pc).offer;
        assert!(audience.leave(&pc, 7) && seat() == Seat::Waiting);
        audience.take_seat((&pc, fourth), 8, link.clone(), can);
        assert_eq!(seat(), Seat::Watching);
    }
}
