//! A shared screen, as a class of made-up students sees it.
//!
//! The same packets reach every student. Here they would all be decoded by one PC,
//! so only the first copy of each is, and the whole class looks at the result.

use std::{
    mem::Discriminant,
    sync::{Arc, Mutex, mpsc},
};

use roomwright_student::View;
use rw_media::Scaler;
use rw_proto::{MediaPacket, MediaPayload, StreamId};
use rw_student::{AskAgain, Player, Showing};

use super::screens::{Job, SIZE, lock};

/// What is left of a made-up monitor below the bar of a window that covers it. A
/// picture of this size needn't be scaled again whenever it is drawn.
pub const LARGEST: (u32, u32) = (SIZE.0, SIZE.1 - 49);

#[derive(Default)]
pub struct ClassShare {
    player: Mutex<Option<(Player, Seen)>>,
    /// The picture that the class hasn't taken yet.
    newest: Arc<Mutex<Option<(StreamId, View)>>>,
}

impl ClassShare {
    /// Shows a packet to the class, unless another student has brought it already.
    pub fn play(&self, packet: MediaPacket, again: &AskAgain, jobs: &mpsc::Sender<Job>) {
        let mut player = lock(&self.player);
        if player.is_none() {
            match self.start(jobs.clone()) {
                Ok(started) => *player = Some((started, Seen::default())),
                Err(error) => tracing::error!(%error, "a shared screen can't be shown"),
            }
        }
        if let Some((player, seen)) = &mut *player
            && seen.is_new(&packet)
        {
            player.play(packet, again.clone());
        }
    }

    fn start(&self, jobs: mpsc::Sender<Job>) -> std::io::Result<Player> {
        let newest = Arc::clone(&self.newest);
        let mut scaler = Scaler::new();
        Player::start(move |stream, showing| {
            let view = match showing {
                Showing::Picture(frame) => match scaler.fit(frame, LARGEST.0, LARGEST.1) {
                    Ok(fitted) => Showing::Picture(fitted).into(),
                    Err(error) => return tracing::warn!(%error, "a picture is left out"),
                },
                paused @ Showing::Paused(_) => paused.into(),
            };
            if lock(&newest).replace((stream, view)).is_none() {
                // Nobody listens any more while the class is leaving.
                let _ = jobs.send(Job::View);
            }
        })
    }

    /// The newest picture, if the class hasn't seen it.
    pub fn take(&self) -> Option<(StreamId, View)> {
        lock(&self.newest).take()
    }

    /// Nobody is shown a screen any more.
    pub fn end(&self) {
        *lock(&self.player) = None;
        *lock(&self.newest) = None;
    }
}

/// The packets that have come in last.
#[derive(Default)]
struct Seen {
    stream: Option<StreamId>,
    sequence: u32,
    /// Everything with this number. A complete picture for someone who is out of
    /// step has the same one as the change before it.
    kinds: Vec<(Discriminant<MediaPayload>, usize)>,
}

impl Seen {
    fn is_new(&mut self, packet: &MediaPacket) -> bool {
        let kind = (std::mem::discriminant(&packet.payload), packet.payload.size());
        let ahead = packet.sequence.wrapping_sub(self.sequence) as i32;
        match self.stream {
            // What is left of an earlier share.
            Some(stream) if packet.stream.0 < stream.0 => return false,
            Some(stream) if packet.stream == stream && ahead <= 0 => {
                if ahead < 0 || self.kinds.contains(&kind) {
                    return false;
                }
            }
            _ => self.kinds.clear(),
        }
        self.stream = Some(packet.stream);
        self.sequence = packet.sequence;
        self.kinds.push(kind);
        true
    }
}

#[cfg(test)]
mod tests {
    use rw_proto::ScreenState;

    use super::*;

    #[test]
    fn every_packet_counts_once_whoever_brings_it() {
        let mut seen = Seen::default();
        let mut is_new = |stream, sequence, payload| {
            let (width, height) = (320, 200);
            let stream = StreamId(stream);
            seen.is_new(&MediaPacket { stream, sequence, width, height, payload })
        };
        let picture = || MediaPayload::Picture(vec![1, 2, 3].into());
        let changes = || MediaPayload::Patches(Vec::new());

        assert!(is_new(1000, 0, picture()));
        assert!(!is_new(1000, 0, picture()), "the next student brings the same");
        assert!(is_new(1000, 1, changes()));
        assert!(is_new(1000, 2, changes()));
        assert!(!is_new(1000, 1, changes()), "someone's connection is slower");
        assert!(is_new(1000, 2, picture()), "help for someone who is out of step");
        assert!(!is_new(1000, 2, picture()));
        assert!(!is_new(1000, 2, changes()));
        assert!(is_new(1000, 3, MediaPayload::State(ScreenState::Protected)));

        assert!(is_new(1001, 0, picture()), "another share starts from the beginning");
        assert!(!is_new(1000, 4, changes()), "too late");
        // The numbers go round.
        assert!(is_new(1002, u32::MAX, picture()));
        assert!(is_new(1002, 0, changes()));
        assert!(!is_new(1002, u32::MAX, picture()));
    }
}
