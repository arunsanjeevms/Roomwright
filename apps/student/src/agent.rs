//! What runs in the session of whoever is signed in: the desk, the tray icon and
//! the student's windows. The service starts it and holds the other end of its
//! pipes.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    sync::{Arc, mpsc},
    time::Duration,
};

use anyhow::Context;
use rw_student::run_agent;
use rw_win::{session, system};
use slint::{ComponentHandle, Timer, TimerMode, winit_030::winit::window::WindowAttributes};
use tokio::fs::File;

use crate::{Practice, RealPc, SceneInbox, StudentWindows, screen::RealScreen, ui::Tray};

/// A window that has just been opened can be placed after this.
const SOON: Duration = Duration::from_millis(40);
const NOW_AND_THEN: Duration = Duration::from_millis(500);

thread_local! {
    static CURRENT: RefCell<Weak<StudentWindows>> = const { RefCell::new(Weak::new()) };
}

fn with_windows(action: fn(&StudentWindows)) {
    if let Some(windows) = CURRENT.with_borrow(Weak::upgrade) {
        action(&windows);
    }
}
