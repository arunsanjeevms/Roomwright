//! Captures the screen once and turns it into what each console asked to see.

use std::{
    sync::{Arc, Condvar, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use rw_media::{Frame, Grab, MediaError, ScreenSource, delta::DeltaEncoder, jpeg, scale::Scaler};
use rw_proto::{
    MediaPacket, MediaPayload, MonitorChoice, ScreenState, StreamId, ViewOptions, WallOptions,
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
/// How soon to look again when the network is behind.
const ROOM_CHECK: Duration = Duration::from_millis(15);

/// The latest thing seen on screen.
#[derive(Clone, Default)]
pub(crate) struct Shot {
    /// Goes up whenever the content changes, so a stream can tell whether it has
    /// already sent this one. Zero means that nothing has been captured yet.
    number: u64,
    content: Content,
}

#[derive(Clone)]
enum Content {
    Picture(Arc<Frame>),
    State(ScreenState),
}
