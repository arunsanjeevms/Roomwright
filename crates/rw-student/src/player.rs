//! Turns the packets of a shared screen back into pictures.

use std::{
    sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel},
    thread,
    time::{Duration, Instant},
};

use rw_media::{Applied, Canvas, Frame};
use rw_proto::{MediaPacket, ScreenState, StreamId};
use tokio::sync::mpsc::WeakSender;

use crate::desk::Order;

/// The largest shared picture that is accepted: a 4K monitor.
const MOST_PIXELS: u32 = 3840 * 2160;
/// Packets waiting to be decoded. More means that this PC can't keep up, and then
/// a complete picture is better than a long delay.
const BACKLOG: usize = 8;
/// Asking more often would only add to whatever made a packet go missing.
const PAUSE: Duration = Duration::from_millis(500);
const LONGEST_SKIP: Duration = Duration::from_millis(150);

/// Asks the console for a complete picture of the shared screen, from any thread.
#[derive(Clone)]
pub struct AskAgain(pub(crate) WeakSender<Order>);

impl AskAgain {
    pub fn ask(&self) {
        if let Some(desk) = self.0.upgrade() {
            // If this many orders are waiting, the next gap will ask again.
            let _ = desk.try_send(Order::RefreshShare);
        }
    }
}

/// What a shared screen looks like now.
pub enum Showing<'a> {
    Picture(&'a Frame),
    /// Why there is no picture at the moment.
    Paused(ScreenState),
}

/// Decodes shared screens on a thread of its own, which ends when this is dropped.
pub struct Player {
    packets: SyncSender<(MediaPacket, AskAgain)>,
}

impl Player {
    /// `show` is called on the player's thread. While it is busy or packets pile
    /// up, pictures in between are skipped.
    pub fn start(
        show: impl FnMut(StreamId, Showing<'_>) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (packets, inbox) = sync_channel(BACKLOG);
        thread::Builder::new().name("rw-share".into()).spawn(move || play(&inbox, show))?;
        Ok(Self { packets })
    }

    /// Never waits. A packet that finds no room leaves a gap, and the player then
    /// asks for a complete picture.
    pub fn play(&self, packet: MediaPacket, again: AskAgain) {
        if let Err(TrySendError::Full(_)) = self.packets.try_send((packet, again)) {
            tracing::debug!("skipped a shared picture because decoding is behind");
        }
    }
}

fn play(inbox: &Receiver<(MediaPacket, AskAgain)>, mut show: impl FnMut(StreamId, Showing<'_>)) {
    let mut canvas = Canvas::new(MOST_PIXELS);
    let mut stream = None;
    let mut asked: Option<Instant> = None;
    // Whether the canvas holds something that hasn't been shown.
    let mut news = false;
    let mut shown = Instant::now();
    let mut next = None;
    while let Some((packet, again)) = next.take().or_else(|| inbox.recv().ok()) {
        if stream.replace(packet.stream) != Some(packet.stream) {
            canvas = Canvas::new(MOST_PIXELS);
            asked = None;
            news = false;
        }
        let was = canvas.state();
        let applied = canvas.apply(&packet).unwrap_or_else(|error| {
            tracing::warn!(%error, "a shared picture could not be read");
            Applied::NeedsRefresh
        });
        if applied == Applied::NeedsRefresh && asked.is_none_or(|asked| asked.elapsed() >= PAUSE) {
            asked = Some(Instant::now());
            again.ask();
        }
        news |= applied == Applied::Updated || canvas.state() != was;
        // Drawing takes longer than decoding, so only the newest picture is worth
        // it. On a PC that is always behind, one now and then still has to show.
        next = inbox.try_recv().ok();
        if !news || (next.is_some() && shown.elapsed() < LONGEST_SKIP) {
            continue;
        }
        news = false;
        shown = Instant::now();
        match (canvas.state(), canvas.frame()) {
            (ScreenState::Live, Some(frame)) => show(packet.stream, Showing::Picture(frame)),
            (ScreenState::Live, None) => {}
            (state, _) => show(packet.stream, Showing::Paused(state)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use rw_media::{DeltaEncoder, TestPattern};
    use rw_proto::MediaPayload;

    use super::*;

    const SIZE: (u16, u16) = (320, 180);

    fn packet(stream: u32, sequence: u32, payload: MediaPayload) -> MediaPacket {
        MediaPacket { stream: StreamId(stream), sequence, width: SIZE.0, height: SIZE.1, payload }
    }

    /// What the player showed, in a form that is easy to compare.
    fn player() -> (Player, mpsc::Receiver<(u32, Option<Frame>)>) {
        let (send, shown) = mpsc::channel();
        let player = Player::start(move |stream, showing| {
            let picture = match showing {
                Showing::Picture(frame) => Some(frame.clone()),
                Showing::Paused(_) => None,
            };
            let _ = send.send((stream.0, picture));
        });
        (player.unwrap(), shown)
    }

    #[tokio::test]
    async fn a_gap_asks_for_a_complete_picture_once() {
        let (orders, mut inbox) = tokio::sync::mpsc::channel(8);
        let again = AskAgain(orders.downgrade());
        let source = TestPattern::new(1, u32::from(SIZE.0), u32::from(SIZE.1));
        let mut encoder = DeltaEncoder::new();
        let mut encode = |step, full| {
            encoder.encode(&source.frame_at(step), 80, full).unwrap().expect("something new")
        };
        let (player, shown) = player();
        let limit = Duration::from_secs(5);

        player.play(packet(1, 0, encode(0, false)), again.clone());
        assert!(shown.recv_timeout(limit).unwrap().1.is_some());
        // Number 1 is lost on the way.
        let _lost = encode(1, false);
        for sequence in 2..5 {
            player.play(packet(1, sequence, encode(u64::from(sequence), false)), again.clone());
        }
        let asked = tokio::time::timeout(limit, inbox.recv()).await.unwrap();
        assert!(matches!(asked, Some(Order::RefreshShare)));
        player.play(packet(1, 5, encode(5, true)), again.clone());
        assert!(shown.recv_timeout(limit).unwrap().1.is_some());
        assert!(
            inbox.try_recv().is_err(),
            "it asked again although nobody could have answered yet"
        );
    }

    #[test]
    fn a_pause_and_another_share_are_told_apart() {
        let (orders, _inbox) = tokio::sync::mpsc::channel(8);
        let again = AskAgain(orders.downgrade());
        let picture = |seed| {
            let frame = TestPattern::new(seed, u32::from(SIZE.0), u32::from(SIZE.1)).frame_at(0);
            DeltaEncoder::new().encode(&frame, 80, true).unwrap().unwrap()
        };
        let (player, shown) = player();
        let limit = Duration::from_secs(5);
        let next = || shown.recv_timeout(limit).unwrap();

        player.play(packet(1, 0, picture(1)), again.clone());
        assert!(matches!(next(), (1, Some(_))));
        let blocked = MediaPayload::State(ScreenState::Protected);
        player.play(packet(1, 1, blocked), again.clone());
        assert!(matches!(next(), (1, None)));
        player.play(packet(2, 0, picture(2)), again.clone());
        assert!(matches!(next(), (2, Some(_))));
    }
}
