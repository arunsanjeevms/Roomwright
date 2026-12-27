//! Turns picture packets into pictures a window can show, away from the
//! interface thread.
//!
//! Two threads do the work: one for the board and one for close-up views, so
//! that one large picture never holds up the board. Only the newest picture of
//! each stream is kept. A slow window skips pictures instead of falling behind.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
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
    pub state: ScreenState,
    /// The newest picture, unless only the state changed.
    pub picture: Option<SharedPixelBuffer<Rgba8Pixel>>,
    /// How many pictures arrived, including those that were skipped.
    pub count: u32,
}

type Key = (PublicKey, StreamId);
type Ready = Arc<Mutex<HashMap<Key, Shown>>>;

enum Job {
    Packet(PublicKey, MediaPacket),
    Forget(PublicKey),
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
    ready: Ready,
}
