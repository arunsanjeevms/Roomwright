//! What the student is shown, as one value. The windows only have to draw it.

use jiff::Timestamp;
use rw_proto::{
    Answer, InputEvent, Letter, MessageId, PowerAction, PublicKey, Reply, Role, RunCommand,
    ShareOptions,
};
use serde::{Deserialize, Serialize};

/// Tells one connection apart from another, even from the same console.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SessionId(pub u64);

/// A console that is connected right now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Viewer {
    pub key: PublicKey,
    pub name: String,
    pub role: Role,
}

/// What the student is told about who can see their screen. The console has no
/// way to change or hide it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Watching {
    pub connected: Vec<String>,
    /// Sees this screen as a small picture among the others.
    pub on_wall: Vec<String>,
    /// Is looking closely at this screen in particular.
    pub close_up: Vec<String>,
    /// Is showing this screen to other students.
    pub for_class: Vec<String>,
    /// Has the mouse and keyboard.
    pub control: Option<String>,
    /// Has a command line open here.
    pub command_line: Vec<String>,
}

/// The cover over every monitor when a teacher wants everyone to look up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EyesUp {
    pub from: String,
    pub text: String,
}

/// A message or question, and who sent it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Received {
    pub from: String,
    pub letter: Letter,
    /// False while the teacher wants it to stay.
    pub can_close: bool,
}

/// A screen that a teacher shows here. Its pictures come separately.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedScreen {
    pub from: String,
    pub options: ShareOptions,
}

/// A countdown to the moment when the PC is switched off or the student signed out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leaving {
    pub from: String,
    pub action: PowerAction,
    pub at: Timestamp,
}

/// Somebody keeps the sound at or below this many percent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundLimit {
    pub from: String,
    pub loudest: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scene {
    pub leaving: Option<Leaving>,
    pub watching: Watching,
    /// Whose wish it is that this keyboard and mouse rest.
    pub locked_by: Option<String>,
    pub eyes_up: Option<EyesUp>,
    pub shared: Option<SharedScreen>,
    /// In the order to show them.
    pub letters: Vec<Received>,
    pub hand_up: bool,
    pub sound: Option<SoundLimit>,
}

/// Something that a teacher has just done here, for the student to know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct News {
    pub from: String,
    pub deed: Deed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Deed {
    Opened(String),
    /// By the name that people know the program by.
    Closed(String),
    /// It is still there, and may be asking whether to save.
    Closing(String),
    SetVolume(u8),
    ShowedDesktop,
    /// Files have arrived in this folder.
    Received {
        /// The first of them, by the name that it has here.
        name: String,
        count: usize,
        folder: String,
        opened: bool,
    },
    /// Looked for files whose names have this in them, or for all if it's empty.
    LookedFor {
        what: String,
        folder: String,
    },
    /// Copied files from this folder to the teacher's PC.
    Collected {
        name: String,
        count: usize,
        folder: String,
    },
    /// Put files from this folder into the Recycle Bin.
    Deleted {
        name: String,
        count: usize,
        folder: String,
    },
    OpenedCommandLine,
}

impl Deed {
    /// What the student should hear about a command that has been carried out.
    pub(crate) fn of(command: &RunCommand, done: &Reply) -> Option<Self> {
        match (command, done) {
            (RunCommand::Open(launch), _) => Some(Self::Opened(launch.what.clone())),
            (RunCommand::Close { .. }, Reply::Closed { name, left: 0 }) => {
                Some(Self::Closed(name.clone()))
            }
            (RunCommand::Close { .. }, Reply::Closed { name, .. }) => {
                Some(Self::Closing(name.clone()))
            }
            (RunCommand::Volume(percent), _) => Some(Self::SetVolume(*percent)),
            (RunCommand::ShowDesktop, _) => Some(Self::ShowedDesktop),
            _ => None,
        }
    }
}

/// What a student does in Roomwright's own windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StudentAction {
    RaiseHand(bool),
    Close(MessageId),
    Answer {
        id: MessageId,
        answer: Answer,
    },
    CloseShared,
    /// Only counts while the teacher lets this student use the shared screen.
    UseShared(InputEvent),
}
