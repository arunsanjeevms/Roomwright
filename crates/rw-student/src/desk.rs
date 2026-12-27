//! Carries out commands in the signed-in user's session.
//!
//! Whatever a console keeps in place here, such as a locked keyboard, belongs to
//! its connection. When the connection ends for any reason, so does the lock.

use std::{collections::HashMap, fmt, sync::Arc, time::Duration};

use rw_media::{CaptureError, Grab, ScreenSource, jpeg};
use rw_proto::{
    Command, HelpCommand, Hold, InputEvent, KeyStep, LONGEST_TEXT, Letter, LetterKind, LookCommand,
    MediaPacket, MessageId, MonitorChoice, PublicKey, Refusal, Reply, ScreenState, StreamId,
    StudentEvent, StudentStatus, TalkCommand,
};
use tokio::{
    sync::{Notify, mpsc, oneshot, watch},
    task::{JoinHandle, spawn_blocking},
    time::{MissedTickBehavior, interval},
};

use crate::{
    EyesUp, Received, Scene, SessionId, StudentAction, Viewer, Watching,
    streams::{self, Hub},
};

const STATUS_INTERVAL: Duration = Duration::from_secs(2);
/// Idle time is reported in steps, so a quiet PC doesn't send a constant trickle
/// of updates that all say the same thing.
const IDLE_STEP: u32 = 30;
const SNAPSHOT_QUALITY: u8 = 90;
/// More open messages than this from one console are refused.
const MOST_LETTERS: usize = 20;
const LONGEST_CLIPBOARD: usize = 1024 * 1024;
const MOST_KEY_STEPS: usize = 200;

/// What the desk needs from Windows, or from a stand-in during tests. Every
/// error is a sentence for the teacher.
pub trait Platform: Send + Sync + 'static {
    fn open_screen(&self) -> Result<Box<dyn ScreenSource>, CaptureError>;
    fn status(&self) -> StudentStatus;
    /// Draws what the student should see from now on.
    fn show(&self, scene: &Scene);
    fn lock_input(&self, locked: bool) -> Result<(), String>;
    fn input(&self, event: InputEvent, monitor: MonitorChoice);
    fn press_keys(&self, steps: &[KeyStep]) -> Result<(), String>;
    fn clipboard(&self) -> Result<String, String>;
    fn set_clipboard(&self, text: &str) -> Result<(), String>;
}

/// The way to one console.
pub trait ConsolePort: Send + Sync + 'static {
    fn has_room(&self) -> bool;
    /// Returns whether the packet was accepted.
    fn send_media(&self, packet: MediaPacket) -> bool;
    fn send_event(&self, event: StudentEvent);
}

pub(crate) type Answering = oneshot::Sender<Result<Reply, Refusal>>;

pub(crate) enum Order {
    Attach { session: SessionId, viewer: Viewer, port: Arc<dyn ConsolePort> },
    Detach(SessionId),
    Run { session: SessionId, command: Command, reply: Answering },
    Input { session: SessionId, event: InputEvent },
    Student(StudentAction),
}

/// Sends work to a [`Desk`].
#[derive(Clone)]
pub struct DeskHandle {
    pub(crate) orders: mpsc::Sender<Order>,
    pub(crate) status: watch::Receiver<StudentStatus>,
}

impl fmt::Debug for DeskHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeskHandle")
    }
}
