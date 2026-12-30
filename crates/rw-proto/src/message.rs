use bytes::Bytes;
use serde::{Deserialize, Serialize};

use crate::{
    Answer, Blocked, CameraCommand, CameraEvent, CodecError, EquipmentCommand, EquipmentState,
    HardwareAddress, HelpCommand, InputEvent, MIN_PROTOCOL_VERSION, MediaPacket, MessageId,
    MonitorChoice, MonitorInfo, PROTOCOL_VERSION, PowerState, PublicKey, RecordOptions, RequestId,
    Role, RulesCommand, RulesState, RunCommand, RunningProgram, ScreenState, ShareCommand,
    ShareEvent, StreamId, SystemReport, TalkCommand, TerminalCommand, TerminalEvent, UsageCommand,
    UsagePage, UsageState, ViewOptions, VoiceCommand, VoiceEvent, VoicePacket, WallOptions,
    files::{FileCommand, FileReply},
    frame::Channel,
};

/// What this device can do, so the other side only offers what will work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub h264_encode: bool,
    pub h264_decode: bool,
    /// Disruptive actions are logged instead of carried out.
    pub dry_run: bool,
    /// The console may ask the student to switch the camera on. Whoever enrolled the PC
    /// allowed that.
    pub camera: bool,
}

/// The first message each way on a new connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub min_protocol: u16,
    pub max_protocol: u16,
    pub app_version: String,
    /// The PC's name on the student side, or the teacher's display name on the
    /// console side. Students see the latter whenever they are being viewed.
    pub name: String,
    pub capabilities: Capabilities,
    /// Present only on a student PC's first connection. It proves the PC holds
    /// the enrolment token without sending the token itself.
    pub enrolment_proof: Option<[u8; 32]>,
    /// The student PC's network cards, so that it can be woken when it is off.
    pub cards: Vec<HardwareAddress>,
    /// What the console may do on this student PC, so that it only offers what will
    /// be allowed.
    pub role: Option<Role>,
}

impl Hello {
    pub fn new(name: impl Into<String>, capabilities: Capabilities) -> Self {
        Self {
            min_protocol: MIN_PROTOCOL_VERSION,
            max_protocol: PROTOCOL_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            name: name.into(),
            capabilities,
            enrolment_proof: None,
            cards: Vec::new(),
            role: None,
        }
    }
}

/// Seeing screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LookCommand {
    WatchWall(WallOptions),
    StopWall,
    OpenView(ViewOptions),
    CloseView(StreamId),
    /// Ask for a complete picture, after joining late or losing a packet.
    Refresh(StreamId),
    Snapshot(MonitorChoice),
    /// Starts to send pictures for a recording, in place of an earlier one.
    Record(RecordOptions),
    StopRecording,
}

/// Something a console asks a student PC to do. Every command gets a reply.
///
/// New variants go at the end: older peers must keep reading the ones they know.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    Look(LookCommand),
    Help(HelpCommand),
    Talk(TalkCommand),
    Share(ShareCommand),
    Run(RunCommand),
    Files(FileCommand),
    Terminal(TerminalCommand),
    Rules(RulesCommand),
    Usage(UsageCommand),
    Equipment(EquipmentCommand),
    /// What this PC is and has. Only administrators also see who uses it.
    System,
    Voice(VoiceCommand),
    Camera(CameraCommand),
}

impl Command {
    /// The least powerful role that may use this command. The student side
    /// checks it, so a modified console gains nothing.
    pub fn required_role(&self) -> Role {
        match self {
            // Looking is over in a moment. What is recorded stays.
            Command::Look(LookCommand::Record(_) | LookCommand::StopRecording) => Role::Teacher,
            Command::Look(_) => Role::Viewer,
            Command::Help(_)
            | Command::Talk(_)
            | Command::Share(_)
            | Command::Run(_)
            | Command::Rules(_)
            | Command::Equipment(_)
            | Command::System
            | Command::Voice(_)
            | Command::Camera(_) => Role::Teacher,
            Command::Files(files) => files.required_role(),
            Command::Usage(UsageCommand::Read { .. }) => Role::Teacher,
            // Whoever can type commands can do everything that the student can, and what
            // a PC notes about people isn't for one teacher to decide.
            Command::Terminal(_) | Command::Usage(_) => Role::Admin,
        }
    }

    /// The way it takes. Files give way to everything else, so that nobody notices
    /// them. The answer comes back the same way.
    pub fn channel(&self) -> Channel {
        match self {
            Command::Files(_) | Command::Usage(_) | Command::System => Channel::Bulk,
            _ => Channel::Control,
        }
    }
}

/// A command in its own envelope.
///
/// A newer console may send commands this build has never heard of. Keeping the
/// command separate means the request's ID still decodes, so the answer can be
/// "not supported" instead of silence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedCommand(Bytes);

impl SealedCommand {
    pub fn new(command: &Command) -> Result<Self, CodecError> {
        crate::encode(command).map(|bytes| Self(bytes.into()))
    }

    pub fn open(&self) -> Result<Command, CodecError> {
        crate::decode(&self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reply {
    Done,
    /// A complete JPEG picture.
    Snapshot(Bytes),
    Clipboard(String),
    Programs(Vec<RunningProgram>),
    /// How closing a program went.
    Closed {
        /// What people call it.
        name: String,
        /// Copies that are still there, perhaps asking whether to save.
        left: u32,
    },
    Files(FileReply),
    Usage(UsagePage),
    System(Box<SystemReport>),
}

/// Why a student PC did not carry out a command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum Refusal {
    #[error("this needs the {} role", .0.label())]
    NeedsRole(Role),
    #[error("nobody is signed in on this PC")]
    NoUser,
    #[error("Windows is showing a protected screen")]
    ProtectedScreen,
    #[error("this PC's client doesn't support that")]
    Unsupported,
    #[error("{0}")]
    Failed(String),
}

/// What a student PC reports about itself whenever something changes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudentStatus {
    pub user: Option<String>,
    pub active_app: Option<String>,
    pub idle_seconds: u32,
    pub screen: ScreenState,
    pub monitors: Vec<MonitorInfo>,
    /// Whether the student's keyboard and mouse are locked right now, by anyone.
    pub locked: bool,
    pub eyes_up: bool,
    /// Which teacher has the mouse and keyboard.
    pub controlled_by: Option<String>,
    /// Everyone whose console is connected. A console leaves itself out.
    pub teachers: Vec<TeacherHere>,
    /// Whoever is signed in may change anything on this PC.
    pub is_admin: bool,
}

/// A teacher whose console is connected to a PC, and what it keeps in place there.
/// Nobody can end what a colleague holds, so they have to know whom to ask.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeacherHere {
    pub console: PublicKey,
    pub name: String,
    pub locks_input: bool,
    pub eyes_up: bool,
    pub shares: bool,
}

/// Where somebody works on a server over Remote Desktop. It is on the network like a PC
/// of its own, at the server's address, and the server vouches for its key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workplace {
    pub key: PublicKey,
    pub name: String,
    pub port: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StudentEvent {
    Status(StudentStatus),
    HandRaised(bool),
    /// The student has read a message and closed it.
    Closed(MessageId),
    Answered {
        id: MessageId,
        answer: Answer,
    },
    Share(ShareEvent),
    /// A countdown started, was called off, or came to nothing.
    Power(PowerState),
    Terminal(TerminalEvent),
    /// Rules were set or taken away, or began or ceased to apply.
    Rules(RulesState),
    Blocked(Blocked),
    /// What the PC notes for reports has changed.
    Usage(UsageState),
    /// Something has come or gone, or belongs to the PC now or no longer.
    Equipment(EquipmentState),
    /// Everybody who works on this server at the moment.
    Workplaces(Vec<Workplace>),
    Voice(VoiceEvent),
    Camera(CameraEvent),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToStudent {
    Hello(Hello),
    Ping(u64),
    Request {
        id: RequestId,
        command: SealedCommand,
    },
    /// Sent without a reply, because input can't wait for a round trip.
    Input(InputEvent),
    /// A picture of a shared screen, on the channel for pictures.
    Media(MediaPacket),
    /// The teacher's voice, on the channel for voices.
    Voice(VoicePacket),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToConsole {
    Hello(Hello),
    Pong(u64),
    Reply {
        id: RequestId,
        result: Result<Reply, Refusal>,
    },
    Event(StudentEvent),
    Media(MediaPacket),
    /// The student's voice, on the channel for voices. It comes only while they are in
    /// a conversation that they accepted.
    Voice(VoicePacket),
    /// This console isn't enrolled here. It comes in place of [`Hello`], and nothing
    /// follows. Without it, a stranger looks like a PC that is too busy to answer.
    Stranger,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CallId, TerminalId, UsageSettings};

    #[test]
    fn an_unknown_command_still_reveals_which_request_it_was() {
        let id = RequestId(41);
        let unknown = SealedCommand(Bytes::from_static(&[0xEE, 0x01, 0x02]));
        let bytes = crate::encode(&ToStudent::Request { id, command: unknown }).unwrap();
        let Ok(ToStudent::Request { id: seen, command }) = crate::decode(&bytes) else {
            panic!("the request itself must decode");
        };
        assert_eq!(seen, id);
        assert!(command.open().is_err());
    }

    #[test]
    fn known_commands_round_trip() {
        let command = Command::Look(LookCommand::Refresh(StreamId(3)));
        let sealed = SealedCommand::new(&command).unwrap();
        assert_eq!(sealed.open().unwrap(), command);
        assert_eq!(command.required_role(), Role::Viewer);
        assert_eq!(command.audit_name(), "look.refresh");
    }

    #[test]
    fn whoever_may_only_look_may_not_record() {
        let options = RecordOptions {
            stream: StreamId(3),
            monitor: MonitorChoice::Primary,
            interval_ms: 1000,
            max_width: 1280,
            max_height: 720,
            quality: 60,
            codec: crate::Codec::H264,
        };
        for look in [LookCommand::Record(options), LookCommand::StopRecording] {
            assert_eq!(Command::Look(look).required_role(), Role::Teacher);
        }
    }

    #[test]
    fn only_an_admin_gets_a_command_line() {
        let close = Command::Terminal(TerminalCommand::Close(TerminalId(1)));
        assert!(Role::Admin.allows(close.required_role()));
        assert!(!Role::Teacher.allows(close.required_role()));
        assert_eq!(close.channel(), Channel::Control);
    }

    #[test]
    fn whoever_may_only_look_may_not_speak() {
        let speak = Command::Voice(VoiceCommand::Speak(CallId(1)));
        assert_eq!((speak.required_role(), speak.channel()), (Role::Teacher, Channel::Control));
    }

    #[test]
    fn a_teacher_reads_reports_but_an_admin_decides_what_is_in_them() {
        let read = Command::Usage(UsageCommand::Read { log: 0, after: 0 });
        assert_eq!((read.required_role(), read.channel()), (Role::Teacher, Channel::Bulk));
        for command in [UsageCommand::Configure(UsageSettings::default()), UsageCommand::Forget] {
            assert_eq!(Command::Usage(command).required_role(), Role::Admin);
        }
    }
}
