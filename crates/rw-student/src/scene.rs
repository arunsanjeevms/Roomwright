//! What the student is shown, as one value. The windows only have to draw it.

use std::fmt;

use jiff::Timestamp;
use rw_policy::{apps::AppPolicy, sites::SitePolicy};
use rw_proto::{
    Answer, Blocked, InputEvent, Letter, MessageId, PowerAction, PublicKey, Reply, Role,
    RunCommand, ShareOptions, UsageSettings,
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
    /// Whoever enrolled this PC lets it ask students to switch their camera on.
    pub may_ask_for_camera: bool,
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
    /// Records this screen.
    pub recording: Vec<String>,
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

/// How far a voice has got here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceStage {
    /// The teacher speaks. Nobody hears the student.
    Speech,
    /// The teacher would like to talk, and the student hasn't said yet.
    Ringing,
    /// Both hear each other.
    Talking,
}

/// A teacher's voice on this PC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceHere {
    pub from: String,
    pub stage: VoiceStage,
    /// The teacher records the conversation.
    pub is_recorded: bool,
}

/// How far a teacher's wish to see the student has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraStage {
    /// The student hasn't said yet, and the camera is off.
    Asked,
    On,
}

/// The student's camera, as far as it concerns a teacher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraHere {
    pub from: String,
    pub stage: CameraStage,
    /// Why there are no pictures although it is on.
    pub trouble: Option<String>,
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

/// Rules that apply here, in the student's words.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesShown {
    pub from: String,
    pub name: String,
    pub lines: Vec<String>,
    /// When they go away by themselves, in seconds since 1970.
    pub until: Option<i64>,
}

/// What this PC notes about how it is used, for the student to look up.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesShown {
    /// Who wanted it.
    pub from: String,
    pub settings: UsageSettings,
    /// Who can read the notes.
    pub readers: Vec<String>,
}

/// Rules as far as they concern whoever is signed in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesHere {
    pub shown: RulesShown,
    pub apps: AppPolicy,
    pub sites: SitePolicy,
    /// How loud the sound may be at most, in percent.
    pub loudest: Option<u8>,
}

/// What is left of the student's time today.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeLeft {
    pub minutes: u32,
    /// The last countdown, once the time is up.
    pub ending: Option<Ending>,
    /// Whether a teacher can give more of it here with their password.
    pub can_extend: bool,
    /// What became of the last try to do so, if nothing.
    pub refused: Option<Refused>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ending {
    pub action: PowerAction,
    pub at: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused {
    /// Tells one try from the next, which may be refused for the same reason.
    pub number: u32,
    pub reason: String,
}

/// Typed by a teacher at the student's PC. It never shows up in a log.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Password(pub String);

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(hidden)")
    }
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
    pub voice: Option<VoiceHere>,
    pub camera: Option<CameraHere>,
    /// The rules that apply right now.
    pub rules: Option<RulesShown>,
    pub time: Option<TimeLeft>,
    /// `None` while nothing is noted.
    pub notes: Option<NotesShown>,
}

/// Something that a teacher or their rules have just done here, for the student to
/// know.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct News {
    pub from: String,
    pub deed: Deed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Wanted to talk, but the student didn't answer in time.
    WantedToTalk,
    /// Asked for the camera, but the student didn't answer in time.
    WantedToSee,
    /// Asked the PC what it is and has.
    LookedUpPc {
        /// Also who uses it, and which networks it knows.
        and_people: bool,
    },
    /// The rules with this name apply from now on.
    SetRules(String),
    /// No rules apply any more.
    LiftedRules,
    /// From now on this PC keeps notes about how it is used.
    KeepsNotes(UsageSettings),
    /// It no longer does.
    KeepsNoNotes,
    /// Gave this many more minutes for today.
    GaveTime(u32),
    /// The time for today is nearly over.
    TimeIsShort {
        minutes: u32,
        /// What the teacher wants to say about that.
        text: String,
    },
    /// The rules don't allow this program.
    StoppedProgram(String),
    /// The same, but it was open before the rules came. It is closed after this many
    /// seconds, so that there is time to save.
    StoppingProgram {
        name: String,
        seconds: u32,
    },
    /// The rules don't allow this page.
    LeftPage {
        what: Blocked,
        /// What the teacher wants to say about that.
        text: Option<String>,
    },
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
    /// Accepts to talk with the teacher. Only then is the microphone here used.
    TakeCall,
    /// Doesn't want to talk, or hangs up.
    EndCall,
    /// Switches the camera on. Only then is it opened.
    CameraOn,
    /// Doesn't want to be seen, or no longer does.
    CameraOff,
    /// Only counts while the teacher lets this student use the shared screen.
    UseShared(InputEvent),
    /// A teacher is here and gives more time.
    MoreTime {
        password: Password,
        minutes: u16,
    },
}
