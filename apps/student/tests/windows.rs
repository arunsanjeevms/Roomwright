//! Uses the student's windows the way a student does, drawn off-screen.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use i_slint_backend_testing::ElementHandle;
use roomwright_student::{
    Placement, SceneInbox, StudentWindows,
    ui::{BannerKind, BannerWindow, EyesUpWindow},
};
use rw_proto::{Answer, Letter, LetterKind, MessageId};
use rw_student::{EyesUp, Received, Scene, StudentAction};
use rw_ui::offscreen::Stage;
use slint::{ComponentHandle, Model};

/// Monitors that nobody can see, and what was placed on them.
struct NoScreen {
    monitors: Rc<Cell<usize>>,
    placed: Rc<RefCell<Vec<String>>>,
}

impl Placement for NoScreen {
    fn monitors(&self) -> usize {
        self.monitors.get()
    }

    fn banner(&self, _window: &BannerWindow) {
        self.placed.borrow_mut().push("banner".into());
    }

    fn cover(&self, _window: &EyesUpWindow, monitor: usize) {
        self.placed.borrow_mut().push(format!("cover {monitor}"));
    }
}

struct Pupil {
    stage: Stage,
    inbox: SceneInbox,
    windows: Rc<StudentWindows>,
    done: Rc<RefCell<Vec<StudentAction>>>,
    monitors: Rc<Cell<usize>>,
    placed: Rc<RefCell<Vec<String>>>,
}
