//! Draws the student's windows with made-up teachers, for the guide and for
//! spotting visual changes. Usage: `shots <folder>`.

use std::{error::Error, path::PathBuf, rc::Rc};

use roomwright_student::{Placement, SceneInbox, StudentWindows, ui};
use rw_proto::{Letter, LetterKind, MessageId};
use rw_student::{EyesUp, Received, Scene};
use rw_ui::offscreen::Stage;
use slint::{ComponentHandle, Global, language::ColorScheme};

struct NoScreen;

impl Placement for NoScreen {
    fn monitors(&self) -> usize {
        1
    }
    fn banner(&self, _window: &ui::BannerWindow) {}
    fn cover(&self, _window: &ui::EyesUpWindow, _monitor: usize) {}
}
