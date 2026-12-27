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
