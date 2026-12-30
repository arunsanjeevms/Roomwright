//! Speaking to students, and talking with one of them.
//!
//! Sound travels in small packets that stand alone, so that one left out is only a short
//! gap. What is in them is up to `rw-media`.
//!
//! A teacher hears a student only after that student has accepted a conversation. The
//! student PC sees to that, whatever a console asks for.

use bytes::Bytes;
use serde::{Deserialize, Serialize};

use crate::CallId;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceCommand {
    /// The teacher speaks and the student listens. Nothing is heard from the student.
    Speak(CallId),
    /// Asks the student for a conversation. Before they accept, neither side hears
    /// anything.
    Call(CallId),
    /// The teacher records this conversation, or no longer does. The student sees it.
    Record {
        call: CallId,
        on: bool,
    },
    End(CallId),
}

/// Why a student PC has ended a call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HungUp {
    /// The student didn't want to talk, or no longer does.
    ByStudent,
    /// Their keyboard and mouse are locked, or a teacher uses them. Whether somebody is
    /// listened to is up to them alone.
    NotFree,
    SignedOut,
    /// The PC couldn't go on.
    Broken(String),
}

/// What a student PC has to say about a voice.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceEvent {
    Accepted(CallId),
    Ended {
        call: CallId,
        why: HungUp,
    },
    /// How loud the voice is there, in percent and 0 while the sound is off, or why it
    /// can't be heard at all.
    Heard {
        call: CallId,
        volume: Result<u8, String>,
    },
    /// Why nothing comes from the student's microphone, or `None` once something does.
    Microphone {
        call: CallId,
        problem: Option<String>,
    },
}

/// A moment of somebody's voice. The link keeps them in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoicePacket {
    pub call: CallId,
    pub sound: Bytes,
}
