use bytes::Bytes;
use serde::{Deserialize, Serialize};

use crate::{
    Answer, CodecError, HelpCommand, InputEvent, LetterKind, MIN_PROTOCOL_VERSION, MediaPacket,
    MessageId, MonitorChoice, MonitorInfo, PROTOCOL_VERSION, RequestId, Role, ScreenState,
    ShareCommand, ShareEvent, StreamId, TalkCommand, ViewOptions, WallOptions,
};

/// What this device can do, so the other side only offers what will work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub h264_encode: bool,
    pub h264_decode: bool,
    /// Disruptive actions are logged instead of carried out.
    pub dry_run: bool,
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
}

impl Command {
    /// The least powerful role that may use this command. The student side
    /// checks it, so a modified console gains nothing.
    pub fn required_role(&self) -> Role {
        match self {
            Command::Look(_) => Role::Viewer,
            Command::Help(_) | Command::Talk(_) | Command::Share(_) => Role::Teacher,
        }
    }

    /// Whether this follows from scrolling or a lost packet rather than from
    /// something the teacher did. Logging it would only bury real actions.
    pub fn is_routine(&self) -> bool {
        matches!(self, Command::Look(LookCommand::Refresh(_) | LookCommand::StopWall))
    }

    /// The words a teacher sent, for the audit log. What was on a clipboard or
    /// typed with keys stays out of it: that may be anything, even a password.
    pub fn audit_detail(&self) -> String {
        const LONGEST: usize = 200;
        let words = match self {
            Command::Help(HelpCommand::Hold(hold)) => hold.eyes_up.as_deref(),
            Command::Talk(TalkCommand::Send(letter)) => Some(letter.text.as_str()),
            _ => None,
        };
        let words = words.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        if words.chars().count() <= LONGEST {
            return words;
        }
        words.chars().take(LONGEST).chain(['…']).collect()
    }

    /// A short, stable name for the audit log.
    pub fn audit_name(&self) -> &'static str {
        match self {
            Command::Look(look) => match look {
                LookCommand::WatchWall(_) => "look.wall.start",
                LookCommand::StopWall => "look.wall.stop",
                LookCommand::OpenView(view) if view.for_class => "share.student-screen",
                LookCommand::OpenView(_) => "look.view.open",
                LookCommand::CloseView(_) => "look.view.close",
                LookCommand::Refresh(_) => "look.refresh",
                LookCommand::Snapshot(_) => "look.snapshot",
            },
            Command::Help(help) => match help {
                HelpCommand::TakeControl(_) => "help.control.start",
                HelpCommand::EndControl => "help.control.end",
                HelpCommand::Hold(hold) => match (hold.lock_input, hold.eyes_up.is_some()) {
                    (_, true) => "help.eyes-up",
                    (true, false) => "help.lock",
                    (false, false) => "help.release",
                },
                HelpCommand::SetClipboard(_) => "help.clipboard.set",
                HelpCommand::GetClipboard => "help.clipboard.get",
                HelpCommand::PressKeys(_) => "help.keys",
            },
            Command::Talk(talk) => match talk {
                TalkCommand::Send(letter) => match letter.kind {
                    LetterKind::Message { .. } => "talk.message",
                    LetterKind::Question { .. } => "talk.question",
                },
                TalkCommand::Withdraw(_) => "talk.withdraw",
                TalkCommand::LowerHand => "talk.lower-hand",
            },
            Command::Share(share) => match share {
                ShareCommand::Show(_) => "share.show",
                ShareCommand::Stop => "share.stop",
            },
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
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToConsole {
    Hello(Hello),
    Pong(u64),
    Reply { id: RequestId, result: Result<Reply, Refusal> },
    Event(StudentEvent),
    Media(MediaPacket),
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(command.is_routine());
    }
}
