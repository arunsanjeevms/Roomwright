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
/// How many channels there are.
pub const CHANNELS: usize = Channel::ALL.len();
const LAST: u8 = 0b1000_0000;

/// Channels in the order they are served: control first, bulk last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Channel {
    Control = 0,
    /// Voices. Everybody notices when these wait, and they are tiny.
    Voice = 1,
    Media = 2,
    Bulk = 3,
}

impl Channel {
    pub const ALL: [Channel; 4] = [Channel::Control, Channel::Voice, Channel::Media, Channel::Bulk];

    /// Upper bound on one message, so a faulty peer can't exhaust memory.
    pub const fn max_message(self) -> usize {
        match self {
            Channel::Control => 1024 * 1024,
            Channel::Voice => 4 * 1024,
            Channel::Media => 16 * 1024 * 1024,
            Channel::Bulk => 1024 * 1024,
        }
    }

    fn of(header: u8) -> Self {
        Self::ALL[usize::from(header & CHANNEL_MASK)]
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("a {channel:?} message of {size} bytes is over the limit")]
    TooLarge { channel: Channel, size: usize },
    #[error("chunk header is not valid")]
    BadHeader,
}

/// A message on its way out, handed over one chunk at a time.
#[derive(Debug)]
pub struct Outgoing {
    channel: Channel,
    remaining: Bytes,
}

impl Outgoing {
    pub fn new(channel: Channel, message: impl Into<Bytes>) -> Result<Self, FrameError> {
        let remaining = message.into();
        if remaining.len() > channel.max_message() {
            return Err(FrameError::TooLarge { channel, size: remaining.len() });
        }
        Ok(Self { channel, remaining })
    }

    /// Replaces `out` with the next chunk. Returns `true` once the message is
    /// finished, after which it must not be called again.
    pub fn next_chunk(&mut self, out: &mut Vec<u8>) -> bool {
        let body = self.remaining.split_to(self.remaining.len().min(MAX_CHUNK_BODY));
        let last = self.remaining.is_empty();
        out.clear();
        out.push(self.channel as u8 | if last { LAST } else { 0 });
        out.extend_from_slice(&body);
        last
    }
}

/// Rebuilds messages from chunks, keeping each channel separate.
#[derive(Debug, Default)]
pub struct Reassembler {
    partial: [Vec<u8>; CHANNELS],
}

impl Reassembler {
    /// Takes one chunk and returns the message it completes, if any.
    pub fn push(&mut self, chunk: &[u8]) -> Result<Option<(Channel, Vec<u8>)>, FrameError> {
        let (&header, body) = chunk.split_first().ok_or(FrameError::BadHeader)?;
        if header & !(CHANNEL_MASK | LAST) != 0 || body.len() > MAX_CHUNK_BODY {
            return Err(FrameError::BadHeader);
        }
        let channel = Channel::of(header);
        let partial = &mut self.partial[channel as usize];
        let size = partial.len() + body.len();
        if size > channel.max_message() {
            return Err(FrameError::TooLarge { channel, size });
        }
        partial.extend_from_slice(body);
        Ok((header & LAST != 0).then(|| (channel, std::mem::take(partial))))
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn chunks(channel: Channel, message: &[u8]) -> Vec<Vec<u8>> {
        let mut outgoing = Outgoing::new(channel, message.to_vec()).unwrap();
        let mut all = Vec::new();
        loop {
            let mut chunk = Vec::new();
            let last = outgoing.next_chunk(&mut chunk);
            all.push(chunk);
            if last {
                return all;
            }
        }
    }

    #[test]
    fn empty_message_is_one_chunk() {
        let parts = chunks(Channel::Control, b"");
        assert_eq!(parts.len(), 1);
        let done = Reassembler::default().push(&parts[0]).unwrap();
        assert_eq!(done, Some((Channel::Control, vec![])));
    }

    #[test]
    fn a_full_chunk_does_not_leave_an_empty_one_behind() {
        assert_eq!(chunks(Channel::Media, &vec![1; MAX_CHUNK_BODY]).len(), 1);
        assert_eq!(chunks(Channel::Media, &vec![1; MAX_CHUNK_BODY + 1]).len(), 2);
    }

    #[test]
    fn control_overtakes_a_picture_in_progress() {
        let picture = vec![9u8; MAX_CHUNK_BODY * 3];
        let parts = chunks(Channel::Media, &picture);
        let control = chunks(Channel::Control, b"stop");
        let mut r = Reassembler::default();
        assert_eq!(r.push(&parts[0]).unwrap(), None);
        assert_eq!(r.push(&control[0]).unwrap(), Some((Channel::Control, b"stop".to_vec())));
        assert_eq!(r.push(&parts[1]).unwrap(), None);
        assert_eq!(r.push(&parts[2]).unwrap(), Some((Channel::Media, picture)));
    }

    #[test]
    fn oversized_messages_are_refused_on_both_sides() {
        let limit = Channel::Control.max_message();
        assert!(Outgoing::new(Channel::Control, vec![0; limit + 1]).is_err());

        let mut r = Reassembler::default();
        let mut chunk = vec![0u8; MAX_CHUNK];
        chunk[0] = Channel::Control as u8;
        let mut result = Ok(None);
        for _ in 0..=limit / MAX_CHUNK_BODY {
            result = r.push(&chunk);
        }
        assert!(matches!(result, Err(FrameError::TooLarge { .. })));
    }

    #[test]
    fn malformed_chunks_are_refused() {
        let mut r = Reassembler::default();
        assert_eq!(r.push(&[]), Err(FrameError::BadHeader));
        assert_eq!(r.push(&[0b0100_0000]), Err(FrameError::BadHeader));
        assert_eq!(r.push(&vec![0; MAX_CHUNK + 1]), Err(FrameError::BadHeader));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        /// However chunks from different channels interleave, every message
        /// comes out whole.
        #[test]
        fn interleaved_messages_survive(
            sizes in prop::array::uniform4(0usize..60_000),
            order in prop::collection::vec(0..CHANNELS, 1..40),
        ) {
            let messages: Vec<Vec<u8>> = sizes
                .into_iter()
                .zip(Channel::ALL)
                .enumerate()
                .map(|(i, (size, channel))| {
                    let size = size.min(channel.max_message());
                    (0..size).map(|b| (b * (i + 3)) as u8).collect()
                })
                .collect();
            let mut queues: Vec<_> = Channel::ALL
                .into_iter()
                .zip(&messages)
                .map(|(c, m)| chunks(c, m).into_iter())
                .collect();
            let mut r = Reassembler::default();
            let mut done = Vec::new();
            for i in order.into_iter().chain((0..CHANNELS).cycle().take(CHANNELS * 8)) {
                if let Some(chunk) = queues[i].next() {
                    done.extend(r.push(&chunk).unwrap());
                }
            }
            prop_assert_eq!(done.len(), CHANNELS);
            for (channel, bytes) in done {
                prop_assert_eq!(&bytes, &messages[channel as usize]);
            }
        }

        /// Hostile bytes may be refused, but must never panic.
        #[test]
        fn arbitrary_chunks_never_panic(
            input in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..64), 0..32),
        ) {
            let mut r = Reassembler::default();
            for chunk in &input {
                let _ = r.push(chunk);
            }
        }
    }
}
