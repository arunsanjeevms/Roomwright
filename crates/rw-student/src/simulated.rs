//! A made-up student PC, for tests and for practising without a classroom. It
//! never looks at the real screen.

use std::{
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use rw_media::{CaptureError, Frame, ScreenSource, TestPattern};
use rw_proto::{
    InputEvent, KeyStep, MediaPacket, MediaPayload, MonitorChoice, StreamId, StudentStatus,
};

use crate::{AskAgain, Platform, Player, Scene, Showing, Watching};

/// How many of the last scenes it remembers.
const MEMORY: usize = 50;

/// What would have reached the PC's keyboard and mouse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pressed {
    Input(InputEvent, MonitorChoice),
    Keys(Vec<KeyStep>),
}

pub struct SimulatedPc {
    seed: u32,
    size: (u32, u32),
    /// `None` if nothing ever moves on its screen.
    pace: Option<Duration>,
    status: Mutex<StudentStatus>,
    scene: Mutex<Scene>,
    /// What it has shown, oldest first.
    shown: Mutex<Vec<Scene>>,
    locked: AtomicBool,
    pressed: Mutex<Vec<Pressed>>,
    clipboard: Mutex<String>,
    /// Starts with the first shared screen.
    player: OnceLock<Option<Player>>,
    shared: Arc<Mutex<Option<(StreamId, Frame)>>>,
    played_video: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SimulatedPc {
    /// PCs with different seeds show different pictures.
    pub fn new(seed: u32) -> Self {
        Self {
            seed,
            size: (1280, 720),
            pace: Some(Duration::from_millis(50)),
            status: Mutex::new(StudentStatus {
                user: Some(format!("student{seed}")),
                ..StudentStatus::default()
            }),
            scene: Mutex::default(),
            shown: Mutex::default(),
            locked: AtomicBool::default(),
            pressed: Mutex::default(),
            clipboard: Mutex::default(),
            player: OnceLock::new(),
            shared: Arc::default(),
            played_video: AtomicBool::default(),
        }
    }

    /// A PC on whose screen nothing moves.
    pub fn still(seed: u32) -> Self {
        Self { pace: None, ..Self::new(seed) }
    }

    pub fn change_status(&self, change: impl FnOnce(&mut StudentStatus)) {
        change(&mut lock(&self.status));
    }

    /// What the student is being told right now about who can see their screen.
    pub fn watching(&self) -> Watching {
        lock(&self.scene).watching.clone()
    }

    /// Everything the student is being shown right now.
    pub fn scene(&self) -> Scene {
        lock(&self.scene).clone()
    }

    /// Whether the student was shown something like this since `forget_shown`, even
    /// if only for a moment. A connection can be back so soon that looking at
    /// `scene` now and then misses what was there in between.
    pub fn has_shown(&self, check: impl Fn(&Scene) -> bool) -> bool {
        lock(&self.shown).iter().any(check)
    }

    pub fn forget_shown(&self) {
        lock(&self.shown).clear();
    }

    /// The picture of a shared screen that the student sees. `None` before the
    /// first one, and while that screen can't be shown.
    pub fn shared_picture(&self) -> Option<Frame> {
        let wanted = lock(&self.scene).shared.as_ref()?.options.stream;
        // One that comes out of the player late belongs to an earlier share.
        lock(&self.shared).clone().filter(|(stream, _)| *stream == wanted).map(|(_, frame)| frame)
    }

    /// Whether part of a shared screen came as video.
    pub fn has_played_video(&self) -> bool {
        self.played_video.load(Ordering::Relaxed)
    }

    pub fn is_locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed)
    }

    /// What the teacher typed and clicked so far.
    pub fn pressed(&self) -> Vec<Pressed> {
        lock(&self.pressed).clone()
    }
}

impl Platform for SimulatedPc {
    fn open_screen(&self) -> Result<Box<dyn ScreenSource>, CaptureError> {
        let (width, height) = self.size;
        let screen = TestPattern::new(self.seed, width, height);
        Ok(Box::new(match self.pace {
            Some(pace) => screen.with_interval(pace),
            None => screen.paused(),
        }))
    }

    fn status(&self) -> StudentStatus {
        lock(&self.status).clone()
    }

    fn show(&self, scene: &Scene) {
        *lock(&self.scene) = scene.clone();
        let mut shown = lock(&self.shown);
        if shown.len() == MEMORY {
            shown.remove(0);
        }
        shown.push(scene.clone());
    }

    fn show_shared(&self, packet: MediaPacket, again: &AskAgain) {
        let player = self.player.get_or_init(|| {
            let shared = Arc::clone(&self.shared);
            let show = move |stream, showing: Showing<'_>| {
                *lock(&shared) = match showing {
                    Showing::Picture(frame) => Some((stream, frame.clone())),
                    Showing::Paused(_) => None,
                };
            };
            Player::start(show).ok()
        });
        if matches!(packet.payload, MediaPayload::H264 { .. }) {
            self.played_video.store(true, Ordering::Relaxed);
        }
        if let Some(player) = player {
            player.play(packet, again.clone());
        }
    }

    fn lock_input(&self, locked: bool) -> Result<(), String> {
        self.locked.store(locked, Ordering::Relaxed);
        Ok(())
    }

    fn input(&self, event: InputEvent, monitor: MonitorChoice) {
        lock(&self.pressed).push(Pressed::Input(event, monitor));
    }

    fn press_keys(&self, steps: &[KeyStep]) -> Result<(), String> {
        lock(&self.pressed).push(Pressed::Keys(steps.to_vec()));
        Ok(())
    }

    fn clipboard(&self) -> Result<String, String> {
        Ok(lock(&self.clipboard).clone())
    }

    fn set_clipboard(&self, text: &str) -> Result<(), String> {
        text.clone_into(&mut lock(&self.clipboard));
        Ok(())
    }
}
