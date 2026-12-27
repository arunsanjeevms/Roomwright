use bytes::Bytes;
use serde::{Deserialize, Serialize};

use crate::{
    Answer, CodecError, HelpCommand, InputEvent, LetterKind, MIN_PROTOCOL_VERSION, MediaPacket,
    MessageId, MonitorChoice, MonitorInfo, PROTOCOL_VERSION, RequestId, Role, ScreenState,
    StreamId, TalkCommand, ViewOptions, WallOptions,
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
}
