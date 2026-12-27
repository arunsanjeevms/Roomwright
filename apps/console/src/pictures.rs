//! Turns picture packets into pictures a window can show, away from the
//! interface thread.
//!
//! Two threads do the work: one for the board and one for close-up views, so
//! that one large picture never holds up the board. Only the newest picture of
//! each stream is kept. A slow window skips pictures instead of falling behind.
//!
//! Pictures and news about connections reach the windows on different paths, so
//! either can be first. The number of the connection sorts that out: a picture
//! waits until the windows know the connection it came in on, and is dropped once
//! they know that it ended.

use std::{
    cmp::Ordering,
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{Receiver, SyncSender, TrySendError, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

use rw_console::MediaHandler;
use rw_media::{Applied, Canvas};
use rw_proto::{MediaPacket, PublicKey, ScreenState, StreamId};
use slint::{Rgba8Pixel, SharedPixelBuffer};

/// The stream that carries the small pictures on the board.
pub const WALL: StreamId = StreamId(1);
/// The stream that carries the close-up view.
pub const CLOSE_UP: StreamId = StreamId(2);

/// The largest picture accepted for a desk on the board, in pixels.
const WALL_PIXELS: u32 = 1280 * 800;
/// The largest close-up. Three full HD monitors side by side fit.
const CLOSE_UP_PIXELS: u32 = 5760 * 2160;
/// Packets waiting for a thread. More than this means it can't keep up.
const BACKLOG: usize = 256;
/// Asking for a complete picture more often than this would only add to
/// whatever made the network lose one.
const REFRESH_PAUSE: Duration = Duration::from_millis(500);

/// What arrived for one stream since the last look.
#[derive(Default)]
pub struct Shown {
    connection: u64,
    pub state: ScreenState,
    /// The newest picture, unless only the state changed.
    pub picture: Option<SharedPixelBuffer<Rgba8Pixel>>,
    /// How many pictures arrived, including those that were skipped.
    pub count: u32,
}

type Key = (PublicKey, StreamId);

/// What the windows have heard about a PC's newest connection.
#[derive(Clone, Copy, Default)]
struct Link {
    connection: u64,
    online: bool,
}

#[derive(Default)]
struct Ready {
    shown: HashMap<Key, Shown>,
    links: HashMap<PublicKey, Link>,
    /// The windows know that there is something to take.
    told: bool,
}

type SharedReady = Arc<Mutex<Ready>>;

fn lock(ready: &SharedReady) -> MutexGuard<'_, Ready> {
    ready.lock().unwrap_or_else(PoisonError::into_inner)
}

enum Job {
    Packet(PublicKey, u64, MediaPacket),
    /// Frees what is kept of a connection, and of any before it.
    Forget(PublicKey, u64),
}

/// What the picture threads tell the rest of the program. Both are called from
/// those threads.
pub struct Signals {
    /// There is something to `take`. It isn't repeated until it has been taken.
    pub ready: Box<dyn Fn() + Send + Sync>,
    /// A stream lost a packet and needs a complete picture.
    pub refresh: Box<dyn Fn(PublicKey, StreamId) + Send + Sync>,
}

#[derive(Clone)]
pub struct Pictures {
    wall: SyncSender<Job>,
    close_up: SyncSender<Job>,
    ready: SharedReady,
}

impl Pictures {
    /// The threads end when the last clone is dropped.
    pub fn start(signals: Signals) -> std::io::Result<Self> {
        let ready = SharedReady::default();
        let signals = Arc::new(signals);
        let start = |name: &str, max_pixels| {
            let (jobs, inbox) = sync_channel(BACKLOG);
            let (ready, signals) = (Arc::clone(&ready), Arc::clone(&signals));
            thread::Builder::new()
                .name(name.into())
                .spawn(move || decode_all(&inbox, &ready, &signals, max_pixels))
                .map(|_| jobs)
        };
        let wall = start("rw-wall", WALL_PIXELS)?;
        let close_up = start("rw-close-up", CLOSE_UP_PIXELS)?;
        Ok(Self { wall, close_up, ready })
    }

    /// Takes packets from the network. It never waits.
    pub fn handler(&self) -> MediaHandler {
        let (wall, close_up) = (self.wall.clone(), self.close_up.clone());
        Arc::new(move |pc, connection, packet| {
            let thread = if packet.stream == CLOSE_UP { &close_up } else { &wall };
            // A lost packet leaves a gap in the numbers. The stream then asks for
            // a complete picture, and every board picture is complete anyway.
            let job = Job::Packet(pc, connection, packet);
            if let Err(TrySendError::Full(_)) = thread.try_send(job) {
                tracing::debug!("skipped a picture because decoding is behind");
            }
        })
    }

    /// The windows have heard that a connection was made, or that it ended. From
    /// now on its pictures are wanted, or not any more. One may have come in
    /// already, so `take` after telling this.
    pub fn link(&self, pc: PublicKey, connection: u64, online: bool) {
        lock(&self.ready).links.insert(pc, Link { connection, online });
        if !online {
            for thread in [&self.wall, &self.close_up] {
                let _ = thread.try_send(Job::Forget(pc, connection));
            }
        }
    }

    /// The PC doesn't belong to this console any more.
    pub fn forget(&self, pc: PublicKey) {
        let link = lock(&self.ready).links.get(&pc).copied();
        if let Some(Link { connection, .. }) = link {
            self.link(pc, connection, false);
        }
    }

    /// Everything that arrived since the last call, from PCs that are connected as
    /// far as the windows know.
    pub fn take(&self) -> HashMap<Key, Shown> {
        let mut ready = lock(&self.ready);
        ready.told = false;
        let mut wanted = HashMap::new();
        for (key, shown) in std::mem::take(&mut ready.shown) {
            let link = ready.links.get(&key.0).copied().unwrap_or_default();
            if shown.connection > link.connection {
                ready.shown.insert(key, shown);
            } else if shown.connection == link.connection && link.online {
                wanted.insert(key, shown);
            }
        }
        wanted
    }
}

struct Stream {
    connection: u64,
    canvas: Canvas,
    asked: Option<Instant>,
}

impl Stream {
    fn new(connection: u64, max_pixels: u32) -> Self {
        Self { connection, canvas: Canvas::new(max_pixels), asked: None }
    }
}

fn decode_all(inbox: &Receiver<Job>, ready: &SharedReady, signals: &Signals, max_pixels: u32) {
    let mut streams: HashMap<Key, Stream> = HashMap::new();
    while let Ok(job) = inbox.recv() {
        let (pc, connection, packet) = match job {
            Job::Packet(pc, connection, packet) => (pc, connection, packet),
            Job::Forget(pc, last) => {
                streams.retain(|(owner, _), stream| *owner != pc || stream.connection > last);
                continue;
            }
        };
        let key = (pc, packet.stream);
        let stream = streams.entry(key).or_insert_with(|| Stream::new(connection, max_pixels));
        match stream.connection.cmp(&connection) {
            Ordering::Less => *stream = Stream::new(connection, max_pixels),
            Ordering::Equal => {}
            Ordering::Greater => continue,
        }
        let applied = stream.canvas.apply(&packet).unwrap_or_else(|error| {
            tracing::warn!(?pc, %error, "a picture could not be read");
            Applied::NeedsRefresh
        });
        if applied == Applied::NeedsRefresh
            && stream.asked.is_none_or(|asked| asked.elapsed() >= REFRESH_PAUSE)
        {
            stream.asked = Some(Instant::now());
            (signals.refresh)(pc, packet.stream);
        }
        let picture = match applied {
            Applied::Updated => stream.canvas.frame().map(|frame| {
                let mut picture = SharedPixelBuffer::new(frame.width, frame.height);
                frame.write_rgba(picture.make_mut_bytes());
                picture
            }),
            Applied::Unchanged | Applied::NeedsRefresh => None,
        };
        let is_news = {
            let mut ready = lock(ready);
            let shown = ready.shown.entry(key).or_default();
            if shown.connection != connection {
                *shown = Shown { connection, ..Shown::default() };
            }
            shown.state = stream.canvas.state();
            if let Some(picture) = picture {
                shown.picture = Some(picture);
                shown.count += 1;
            }
            !std::mem::replace(&mut ready.told, true)
        };
        if is_news {
            (signals.ready)();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use rw_media::{Frame, jpeg};
    use rw_proto::{MediaPayload, Patch};

    use super::*;

    const PC: PublicKey = PublicKey([1; 32]);
    const PATIENCE: Duration = Duration::from_secs(5);

    struct Rig {
        pictures: Pictures,
        ready: Receiver<()>,
        refresh: Receiver<(PublicKey, StreamId)>,
    }

    impl Rig {
        fn new() -> Self {
            let (send_ready, ready) = mpsc::channel();
            let (send_refresh, refresh) = mpsc::channel();
            let pictures = Pictures::start(Signals {
                ready: Box::new(move || {
                    let _ = send_ready.send(());
                }),
                refresh: Box::new(move |pc, stream| {
                    let _ = send_refresh.send((pc, stream));
                }),
            });
            let pictures = pictures.unwrap();
            pictures.link(PC, 1, true);
            Self { pictures, ready, refresh }
        }

        fn send(&self, stream: StreamId, sequence: u32, payload: MediaPayload) {
            self.send_on(1, stream, sequence, payload);
        }

        fn send_on(&self, connection: u64, stream: StreamId, sequence: u32, load: MediaPayload) {
            let packet = MediaPacket { stream, sequence, width: 64, height: 32, payload: load };
            (self.pictures.handler())(PC, connection, packet);
        }

        fn next(&self) -> HashMap<Key, Shown> {
            self.ready.recv_timeout(PATIENCE).expect("nothing arrived");
            self.pictures.take()
        }
    }

    fn frame(blue: u8) -> Frame {
        Frame::filled(64, 32, [blue, 0, 0, 255]).unwrap()
    }

    fn picture(blue: u8) -> MediaPayload {
        MediaPayload::Picture(jpeg::encode(&frame(blue), 95).unwrap())
    }

    #[test]
    fn colours_arrive_the_right_way_round() {
        let rig = Rig::new();
        rig.send(WALL, 0, picture(250));
        let shown = rig.next().remove(&(PC, WALL)).unwrap();
        let pixel = shown.picture.unwrap().as_slice()[0];
        assert!(pixel.b > 230 && pixel.r < 25 && pixel.a == 255, "{pixel:?}");
        assert_eq!((shown.state, shown.count), (ScreenState::Live, 1));
    }

    #[test]
    fn only_the_newest_picture_is_kept_and_the_window_is_told_once() {
        let rig = Rig::new();
        for sequence in 0..5 {
            rig.send(WALL, sequence, picture(50 * sequence as u8));
        }
        let end = Instant::now() + PATIENCE;
        let waiting = |rig: &Rig| {
            let ready = rig.pictures.ready.lock().unwrap();
            ready.shown.get(&(PC, WALL)).map_or(0, |shown| shown.count)
        };
        while waiting(&rig) < 5 {
            assert!(Instant::now() < end);
            thread::sleep(Duration::from_millis(5));
        }
        let shown = rig.next().remove(&(PC, WALL)).unwrap();
        assert!(shown.picture.unwrap().as_slice()[0].b > 180);
        assert!(rig.ready.try_recv().is_err());
    }

    #[test]
    fn a_blocked_screen_is_reported_without_a_picture() {
        let rig = Rig::new();
        rig.send(WALL, 0, MediaPayload::State(ScreenState::Protected));
        let shown = rig.next().remove(&(PC, WALL)).unwrap();
        assert_eq!(shown.state, ScreenState::Protected);
        assert!(shown.picture.is_none());
    }

    #[test]
    fn a_picture_from_before_a_dropout_is_too_late() {
        let rig = Rig::new();
        rig.send(WALL, 0, picture(250));
        assert_eq!(rig.ready.recv_timeout(PATIENCE), Ok(()));
        rig.pictures.link(PC, 1, false);
        assert!(rig.pictures.take().is_empty(), "it was ready before the windows heard");
        rig.send(WALL, 1, picture(250));
        assert!(rig.next().is_empty(), "it was still being decoded");

        // The PC is back, and its first picture is all there is.
        rig.pictures.link(PC, 2, true);
        rig.send_on(2, WALL, 0, picture(100));
        rig.send(WALL, 2, picture(250));
        let shown = rig.next().remove(&(PC, WALL)).unwrap();
        assert!(shown.picture.unwrap().as_slice()[0].b < 130);
        assert!(rig.ready.recv_timeout(Duration::from_millis(100)).is_err());
    }

    #[test]
    fn a_picture_waits_until_the_windows_know_that_the_pc_is_back() {
        let rig = Rig::new();
        rig.send_on(2, WALL, 0, picture(100));
        assert!(rig.next().is_empty());
        // Others don't have to wait for that, and are still announced.
        rig.send(CLOSE_UP, 0, picture(9));
        assert_eq!(rig.next().into_keys().collect::<Vec<_>>(), [(PC, CLOSE_UP)]);

        rig.pictures.link(PC, 1, false);
        assert!(rig.pictures.take().is_empty());
        rig.pictures.link(PC, 2, true);
        let shown = rig.pictures.take().remove(&(PC, WALL)).unwrap();
        assert_eq!((shown.count, shown.picture.is_some()), (1, true));
    }

    #[test]
    fn a_gap_asks_for_a_complete_picture_but_not_again_and_again() {
        let rig = Rig::new();
        let jpeg = jpeg::encode(&frame(9), 90).unwrap();
        let patch = Patch { x: 0, y: 0, width: 64, height: 32, jpeg };
        rig.send(CLOSE_UP, 0, picture(0));
        // Number 1 is missing.
        for sequence in 2..8 {
            rig.send(CLOSE_UP, sequence, MediaPayload::Patches(vec![patch.clone()]));
        }
        assert_eq!(rig.refresh.recv_timeout(PATIENCE), Ok((PC, CLOSE_UP)));
        assert!(rig.refresh.recv_timeout(Duration::from_millis(200)).is_err());
    }
}
