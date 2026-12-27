//! Splits messages into chunks and puts them back together.
//!
//! A chunk is the unit that gets encrypted. Each one names its channel, so a
//! small control message can overtake a large picture that is part-way through.

use bytes::Bytes;

/// Small enough that a control message never waits long behind a picture.
pub const MAX_CHUNK_BODY: usize = 16 * 1024;
pub const CHUNK_HEADER: usize = 1;
pub const MAX_CHUNK: usize = CHUNK_HEADER + MAX_CHUNK_BODY;

const CHANNEL_MASK: u8 = 0b0000_0011;
const LAST: u8 = 0b1000_0000;

/// Channels in the order they are served: control first, bulk last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Channel {
    Control = 0,
    Media = 1,
    Bulk = 2,
}

impl Channel {
    pub const ALL: [Channel; 3] = [Channel::Control, Channel::Media, Channel::Bulk];

    /// Upper bound on one message, so a faulty peer can't exhaust memory.
    pub const fn max_message(self) -> usize {
        match self {
            Channel::Control => 1024 * 1024,
            Channel::Media => 16 * 1024 * 1024,
            Channel::Bulk => 1024 * 1024,
        }
    }

    fn from_bits(bits: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|c| *c as u8 == bits)
    }
}
