//! The real PC behind the desk.

use std::sync::{Mutex, MutexGuard, PoisonError};

use rw_media::{CaptureError, DesktopSource, ScreenSource, TestPattern, monitors};
use rw_proto::{InputEvent, KeyStep, MonitorChoice, ScreenState, StudentStatus};
use rw_student::{Platform, Scene, SimulatedPc};
use rw_win::{
    WinError, clipboard,
    input::{self, Injector, InputLock},
    system::{self, AppWatcher},
};

use crate::SceneInbox;

/// How much of this PC is real.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Practice {
    /// Whatever would disturb the person at this PC is only logged: locking,
    /// remote input and changes to the clipboard.
    pub careful: bool,
    /// Shows a made-up screen, program and user instead of the real ones.
    pub test_picture: bool,
}

struct Facts {
    screen: DesktopSource,
    apps: AppWatcher,
}

pub struct RealPc {
    windows: SceneInbox,
    user: Option<String>,
    facts: Mutex<Facts>,
    lock: Mutex<Option<InputLock>>,
    injector: Mutex<Injector>,
    /// Takes whatever must not reach this PC during practice.
    stand_in: Option<SimulatedPc>,
    test_picture: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn in_words(error: &WinError) -> String {
    tracing::warn!(%error, "Windows refused");
    error.to_string()
}

impl RealPc {
    pub fn new(practice: Practice, windows: SceneInbox) -> Self {
        Self {
            windows,
            user: system::user_name().ok(),
            facts: Mutex::new(Facts { screen: DesktopSource::new(), apps: AppWatcher::default() }),
            lock: Mutex::default(),
            injector: Mutex::default(),
            stand_in: (practice.careful || practice.test_picture).then(|| SimulatedPc::new(1)),
            test_picture: practice.test_picture,
        }
    }
}
