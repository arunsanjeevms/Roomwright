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

/// One step of a saved key sequence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyStep {
    /// A Windows virtual key code, pressed and released.
    Press {
        modifiers: Modifiers,
        key: u16,
    },
    Text(String),
    /// Waits before the next step, for a window that has to open first.
    Pause {
        milliseconds: u16,
    },
}

/// One input event sent while a teacher is helping on a student's PC.
///
/// Positions are fractions of the viewed monitor, from 0 to 65535 on each axis,
/// so they stay right when the picture is scaled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputEvent {
    Move {
        x: u16,
        y: u16,
    },
    Button {
        button: PointerButton,
        down: bool,
        x: u16,
        y: u16,
    },
    /// In steps of a mouse wheel notch divided by 120, as Windows counts them.
    Wheel {
        dx: i16,
        dy: i16,
    },
    /// A Windows virtual key code. Used for keys that don't type anything, and
    /// together with Ctrl, Alt or the Windows key.
    Key {
        key: u16,
        down: bool,
    },
    /// Typed text. It arrives as this letter whatever keyboard layout either
    /// side uses.
    Text(char),
    /// Lets go of every held key and button. Sent when focus leaves the view, so
    /// a key can't stay stuck down on the student's PC.
    ReleaseAll,
}
