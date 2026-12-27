//! Message types, versioning and framing shared by the console and the
//! student client.
//!
//! This crate performs no I/O. `rw-link` moves the bytes; this crate says what
//! they mean.

pub mod frame;
mod help;
mod ids;
mod input;
mod media;
mod message;
mod role;
mod talk;

pub use help::{HelpCommand, Hold, InputEvent, KeyStep, Modifiers};
pub use ids::{MessageId, PublicKey, RequestId, StreamId};
pub use input::PointerButton;
pub use media::{
    Codec, MediaPacket, MediaPayload, MonitorChoice, MonitorInfo, Patch, ScreenState, ViewOptions,
    WallOptions,
};
pub use message::{
    Capabilities, Command, Hello, LookCommand, Refusal, Reply, SealedCommand, StudentEvent,
    StudentStatus, ToConsole, ToStudent,
};
pub use role::Role;
pub use talk::{Answer, LONGEST_TEXT, Letter, LetterKind, MOST_CHOICES, TalkCommand};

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
