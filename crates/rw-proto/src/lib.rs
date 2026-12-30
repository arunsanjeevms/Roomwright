//! Message types, versioning and framing shared by the console and the
//! student client.
//!
//! This crate performs no I/O. `rw-link` moves the bytes; this crate says what
//! they mean.

mod audit;
mod camera;
mod equipment;
pub mod files;
pub mod frame;
mod help;
mod ids;
mod input;
mod media;
mod message;
mod role;
mod rules;
mod run;
mod share;
mod system;
mod talk;
mod terminal;
mod usage;
mod voice;

pub use audit::{LogFilter, Logged};
pub use camera::{CameraCommand, CameraEvent, CameraOff, CameraOptions};
pub use equipment::{
    EquipmentCommand, EquipmentState, LastUser, ListedPart, Loss, MOST_CHANGES, MOST_PARTS, Part,
    PartChange, PartEvent, PartKind, Standing,
};
pub use help::{HelpCommand, Hold, InputEvent, KeyStep, Modifiers};
pub use ids::{
    CallId, CameraId, HardwareAddress, MessageId, PublicKey, RequestId, StreamId, TerminalId,
    TransferId,
};
pub use input::PointerButton;
pub use media::{
    Codec, MediaPacket, MediaPayload, MonitorChoice, MonitorInfo, Patch, RecordOptions,
    ScreenState, ViewOptions, WallOptions,
};
pub use message::{
    Capabilities, Command, Hello, LookCommand, Refusal, Reply, SealedCommand, StudentEvent,
    StudentStatus, TeacherHere, ToConsole, ToStudent, Workplace,
};
pub use role::Role;
pub use rules::{
    Blocked, MOST_MINUTES, Rules, RulesCommand, RulesInPlace, RulesState, RulesVersion, UsualRules,
};
pub use run::{
    LONGEST_COUNTDOWN, Launch, Power, PowerAction, PowerState, RunCommand, RunningProgram,
};
pub use share::{ShareCommand, ShareEvent, ShareOptions};
pub use system::{
    Account, Computer, Connection, ConnectionKind, Day, InstalledProgram, KnownNetwork, Membership,
    Neighbour, People, SystemReport, Volume, WindowsFacts,
};
pub use talk::{Answer, LONGEST_TEXT, Letter, LetterKind, MOST_CHOICES, TalkCommand};
pub use terminal::{
    LONGEST_INPUT, PIECE_SIZE, PIECES_AHEAD, Shell, TerminalCommand, TerminalEvent, TerminalSize,
};
pub use usage::{
    LONGEST_KEPT, NOTES_AT_ONCE, PageSeen, SiteDetail, UsageCommand, UsageNote, UsagePage,
    UsageSettings, UsageState, Used,
};
pub use voice::{HungUp, VoiceCommand, VoiceEvent, VoicePacket};

use serde::{Serialize, de::DeserializeOwned};

/// Newest protocol version this build speaks.
pub const PROTOCOL_VERSION: u16 = 1;

/// Oldest protocol version this build still accepts.
pub const MIN_PROTOCOL_VERSION: u16 = 1;

/// Picks the newest version both sides speak, or `None` if there isn't one.
pub fn agree_version(their_min: u16, their_max: u16) -> Option<u16> {
    let newest = PROTOCOL_VERSION.min(their_max);
    let oldest = MIN_PROTOCOL_VERSION.max(their_min);
    (oldest <= newest).then_some(newest)
}

#[derive(Debug, thiserror::Error)]
pub enum CodecError {
    #[error("message could not be encoded: {0}")]
    Encode(postcard::Error),
    #[error("message could not be decoded: {0}")]
    Decode(postcard::Error),
    #[error("message has {0} unexpected trailing bytes")]
    Trailing(usize),
}

pub fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, CodecError> {
    postcard::to_stdvec(value).map_err(CodecError::Encode)
}

/// Decodes a complete message. Leftover bytes are an error, because they mean
/// the two sides disagree about the message's shape.
pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, CodecError> {
    let (value, rest) = postcard::take_from_bytes(bytes).map_err(CodecError::Decode)?;
    if rest.is_empty() { Ok(value) } else { Err(CodecError::Trailing(rest.len())) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_agree_on_the_newest_shared_one() {
        assert_eq!(agree_version(1, 1), Some(1));
        assert_eq!(agree_version(1, 9), Some(PROTOCOL_VERSION));
        assert_eq!(agree_version(PROTOCOL_VERSION + 1, PROTOCOL_VERSION + 4), None);
        assert_eq!(agree_version(0, 0), None);
    }

    #[test]
    fn trailing_bytes_are_rejected() {
        let mut bytes = encode(&ToStudent::Ping(7)).unwrap();
        assert!(matches!(decode::<ToStudent>(&bytes), Ok(ToStudent::Ping(7))));
        bytes.push(0);
        assert!(matches!(decode::<ToStudent>(&bytes), Err(CodecError::Trailing(1))));
    }

    #[test]
    fn unknown_commands_fail_to_decode_instead_of_being_misread() {
        // 0xEE is far beyond any variant we define.
        assert!(matches!(decode::<ToStudent>(&[0xEE, 0x01]), Err(CodecError::Decode(_))));
    }
}
