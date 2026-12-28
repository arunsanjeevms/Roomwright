//! Running the PCs: power, programs, sound and the desktop.

use serde::{Deserialize, Serialize};

use crate::LONGEST_TEXT;

/// The longest countdown before a PC is switched off, in seconds.
pub const LONGEST_COUNTDOWN: u16 = 3600;
const LONGEST_FILE_NAME: usize = 255;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PowerAction {
    ShutDown,
    Restart,
    Sleep,
    Hibernate,
    SignOut,
    /// Shows the Windows lock screen. Everything stays open behind it.
    Lock,
}

impl PowerAction {
    /// Whether it is about the signed-in user and not the whole PC. Only their own
    /// session can do it, and it must never hit whoever signs in next.
    pub fn is_personal(self) -> bool {
        matches!(self, Self::SignOut | Self::Lock)
    }

    /// Whether programs end, so that unsaved work is at stake.
    pub fn ends_programs(self) -> bool {
        matches!(self, Self::ShutDown | Self::Restart | Self::SignOut)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Power {
    pub action: PowerAction,
    /// How long the student has to finish. They see a countdown.
    pub seconds: u16,
    /// Ends programs even if something in them isn't saved. Otherwise Windows lets
    /// them ask the student first.
    pub force: bool,
}

/// A website, document, folder or program, as someone would type it into the
/// Start menu.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launch {
    pub what: String,
    /// For programs. Usually empty.
    pub arguments: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunCommand {
    /// Takes the place of a countdown that is still running.
    Power(Power),
    /// Calls off a countdown.
    StayOn,
    /// Opens something with the rights of the signed-in user.
    Open(Launch),
    /// Lists what is running in the signed-in user's session.
    Programs,
    /// Closes every copy of a program, such as "notepad.exe". Unless it is forced,
    /// the program may ask the student whether to save.
    Close {
        file: String,
        force: bool,
    },
    /// In percent. The student can change it again.
    Volume(u8),
    /// Keeps the sound at or below this many percent, and with 0 silent. It ends
    /// with the connection, or with `None`.
    LimitVolume(Option<u8>),
    /// Minimises every window.
    ShowDesktop,
    Screensaver(bool),
}

impl RunCommand {
    /// Whether it makes sense. A console that follows the rules never sends one
    /// that doesn't.
    pub fn is_valid(&self) -> bool {
        let is_clean = |text: &str| !text.contains('\0');
        match self {
            Self::Power(power) => power.seconds <= LONGEST_COUNTDOWN,
            Self::Open(Launch { what, arguments }) => {
                !what.trim().is_empty()
                    && what.len() + arguments.len() <= LONGEST_TEXT
                    && is_clean(what)
                    && is_clean(arguments)
            }
            Self::Close { file, .. } => {
                !file.trim().is_empty()
                    && file.len() <= LONGEST_FILE_NAME
                    && !file.contains(['\0', '/', '\\', ':', '*', '?'])
            }
            Self::Volume(percent) | Self::LimitVolume(Some(percent)) => *percent <= 100,
            Self::StayOn
            | Self::Programs
            | Self::LimitVolume(None)
            | Self::ShowDesktop
            | Self::Screensaver(_) => true,
        }
    }
}

/// Every copy of one program that runs in the signed-in user's session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningProgram {
    /// What people call it, such as "Notepad".
    pub name: String,
    /// Its file, such as "notepad.exe".
    pub file: String,
    /// The titles of its windows. Without any, it works in the background.
    pub windows: Vec<String>,
    pub memory_kb: u64,
    /// Belongs to Windows or to Roomwright itself, so it can't be closed.
    pub essential: bool,
}

/// Whether a PC is about to be switched off or left.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PowerState {
    #[default]
    Staying,
    Leaving {
        action: PowerAction,
        /// How much of the countdown is left.
        seconds: u32,
    },
    /// The countdown is over, but Windows didn't do it.
    Stuck { action: PowerAction, reason: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sensible_commands_are_valid() {
        let open = |what: &str| {
            RunCommand::Open(Launch { what: what.into(), arguments: String::new() }).is_valid()
        };
        assert!(open("https://example.org/") && open(r"%USERPROFILE%\Desktop\Plan.docx"));
        assert!(!open("  ") && !open("a\0b") && !open(&"x".repeat(LONGEST_TEXT + 1)));

        let close = |file: &str| RunCommand::Close { file: file.into(), force: false }.is_valid();
        assert!(close("Star Hopper.exe"));
        assert!(!close("") && !close(r"C:\Windows\explorer.exe") && !close("*.exe"));

        assert!(RunCommand::Volume(100).is_valid() && !RunCommand::Volume(101).is_valid());
        assert!(RunCommand::LimitVolume(None).is_valid());
        assert!(!RunCommand::LimitVolume(Some(200)).is_valid());
        let power = |seconds| {
            RunCommand::Power(Power { action: PowerAction::ShutDown, seconds, force: false })
        };
        assert!(power(0).is_valid() && power(LONGEST_COUNTDOWN).is_valid());
        assert!(!power(LONGEST_COUNTDOWN + 1).is_valid());
    }

    #[test]
    fn locking_loses_nothing() {
        assert!(PowerAction::Lock.is_personal() && !PowerAction::Lock.ends_programs());
        assert!(PowerAction::SignOut.is_personal() && PowerAction::SignOut.ends_programs());
        assert!(!PowerAction::Sleep.is_personal() && !PowerAction::Sleep.ends_programs());
    }
}
