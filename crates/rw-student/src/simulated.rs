//! A made-up student PC, for tests and for practising without a classroom. It
//! never looks at the real screen.

use std::{
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use rw_media::{CaptureError, ScreenSource, TestPattern};
use rw_proto::{InputEvent, KeyStep, MonitorChoice, StudentStatus};
use tokio::sync::watch;

use crate::{Platform, Scene, Watching};

/// What would have reached the PC's keyboard and mouse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pressed {
    Input(InputEvent, MonitorChoice),
    Keys(Vec<KeyStep>),
}

pub struct SimulatedPc {
    seed: u32,
    size: (u32, u32),
    pace: Duration,
    status: Mutex<StudentStatus>,
    scene: watch::Sender<Scene>,
    locked: watch::Sender<bool>,
    pressed: Mutex<Vec<Pressed>>,
    clipboard: Mutex<String>,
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
            pace: Duration::from_millis(50),
            status: Mutex::new(StudentStatus {
                user: Some(format!("student{seed}")),
                ..StudentStatus::default()
            }),
            scene: watch::Sender::default(),
            locked: watch::Sender::default(),
            pressed: Mutex::default(),
            clipboard: Mutex::default(),
        }
    }

    pub fn change_status(&self, change: impl FnOnce(&mut StudentStatus)) {
        change(&mut lock(&self.status));
    }

    /// What the student is being told right now about who can see their screen.
    pub fn watching(&self) -> Watching {
        self.scene.borrow().watching.clone()
    }

    /// Everything the student is being shown right now.
    pub fn scene(&self) -> Scene {
        self.scene.borrow().clone()
    }

    pub fn watch_scene(&self) -> watch::Receiver<Scene> {
        self.scene.subscribe()
    }

    pub fn is_locked(&self) -> bool {
        *self.locked.borrow()
    }

    /// What the teacher typed and clicked so far.
    pub fn pressed(&self) -> Vec<Pressed> {
        lock(&self.pressed).clone()
    }
}

impl Platform for SimulatedPc {
    fn open_screen(&self) -> Result<Box<dyn ScreenSource>, CaptureError> {
        let (width, height) = self.size;
        Ok(Box::new(TestPattern::new(self.seed, width, height).with_interval(self.pace)))
    }

    fn status(&self) -> StudentStatus {
        lock(&self.status).clone()
    }

    fn show(&self, scene: &Scene) {
        self.scene.send_replace(scene.clone());
    }

    fn lock_input(&self, locked: bool) -> Result<(), String> {
        self.locked.send_replace(locked);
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
