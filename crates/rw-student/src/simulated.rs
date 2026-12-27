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
