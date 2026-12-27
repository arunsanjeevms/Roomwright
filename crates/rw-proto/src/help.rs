//! Helping on a student's PC and getting the room's attention.

use serde::{Deserialize, Serialize};

use crate::{MonitorChoice, PointerButton};

/// What a console keeps in place on a PC. It ends by itself when that console
/// disconnects, so a crash or a pulled cable never leaves a student locked out.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    /// The student's own keyboard and mouse do nothing.
    pub lock_input: bool,
    /// Covers every monitor with this text.
    pub eyes_up: Option<String>,
}

impl Hold {
    pub fn is_nothing(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HelpCommand {
    /// Takes the mouse and keyboard, for the monitor that is being viewed.
    /// Refused while another console has them.
    TakeControl(MonitorChoice),
    EndControl,
    /// Replaces whatever this console held before.
    Hold(Hold),
    SetClipboard(String),
    GetClipboard,
    PressKeys(Vec<KeyStep>),
}

/// Keys held down together with another one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Modifiers {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub windows: bool,
}
