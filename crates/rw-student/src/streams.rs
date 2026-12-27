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

    /// Waits until the interval has passed since `began`.
    fn wait(&self, began: Instant) {
        let mut interval = self.interval.lock().unwrap_or_else(PoisonError::into_inner);
        while let Some(left) = interval.checked_sub(began.elapsed()).filter(|d| !d.is_zero()) {
            interval =
                self.changed.wait_timeout(interval, left).unwrap_or_else(PoisonError::into_inner).0;
        }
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
        pace.wait(began);
    }
}

fn publish_new(publish: &watch::Sender<Shot>, content: Content) {
    publish.send_modify(|shot| {
        shot.number += 1;
        shot.content = content;
    });
}
