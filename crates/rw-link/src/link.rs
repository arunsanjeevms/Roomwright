//! A running connection. It sends the most urgent message first, notices when
//! the other side goes quiet, and records why it ended.

use std::{io, sync::Arc, time::Duration};

use bytes::Bytes;
use rw_proto::{
    PublicKey,
    frame::{CHANNELS, Channel, FrameError, MAX_CHUNK, Outgoing, Reassembler},
};
use snow::StatelessTransportState;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{mpsc, watch},
    time::{sleep, timeout},
};

use crate::Secured;

/// Added to every encrypted chunk so that tampering is detected.
const TAG: usize = 16;
const MAX_SEALED: usize = MAX_CHUNK + TAG;

#[derive(Clone, Copy, Debug)]
pub struct LinkOptions {
    /// How often to say something when there is nothing to send.
    pub heartbeat: Duration,
    /// How long the other side may be quiet before the link counts as dead. This
    /// must stay below the ten seconds after which a student PC's input lock
    /// releases itself.
    pub silence_limit: Duration,
}

impl Default for LinkOptions {
    fn default() -> Self {
        Self { heartbeat: Duration::from_secs(2), silence_limit: Duration::from_secs(8) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseReason {
    /// This side ended the connection.
    Local,
    /// The other side ended it, or its program stopped.
    PeerClosed,
    /// Nothing arrived within the silence limit.
    Silent,
    /// Data arrived that was damaged or tampered with.
    Corrupt,
    Network(io::ErrorKind),
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    #[error("the connection is closed")]
    Closed,
    #[error("an earlier message on this channel is still waiting")]
    Busy,
    #[error(transparent)]
    TooLarge(#[from] FrameError),
}

/// Sends messages. Clones share one connection.
#[derive(Clone)]
pub struct LinkSender {
    peer: PublicKey,
    queues: [mpsc::Sender<Outgoing>; CHANNELS],
    closed: Arc<watch::Sender<Option<CloseReason>>>,
}

impl LinkSender {
    pub fn peer(&self) -> PublicKey {
        self.peer
    }

    /// Queues a message, waiting if the channel is full.
    pub async fn send(&self, channel: Channel, message: impl Into<Bytes>) -> Result<(), SendError> {
        let outgoing = Outgoing::new(channel, message)?;
        self.queues[channel as usize].send(outgoing).await.map_err(|_| SendError::Closed)
    }

    /// Queues a message, or returns [`SendError::Busy`] if the channel is full.
    pub fn try_send(&self, channel: Channel, message: impl Into<Bytes>) -> Result<(), SendError> {
        let outgoing = Outgoing::new(channel, message)?;
        self.queues[channel as usize].try_send(outgoing).map_err(|error| match error {
            mpsc::error::TrySendError::Full(_) => SendError::Busy,
            mpsc::error::TrySendError::Closed(_) => SendError::Closed,
        })
    }

    /// Whether a message would be queued at once. Capture loops check this first,
    /// so they skip a picture on a slow network instead of falling behind.
    pub fn has_room(&self, channel: Channel) -> bool {
        let queue = &self.queues[channel as usize];
        !queue.is_closed() && queue.capacity() > 0
    }

    /// Ends the connection now. Messages still waiting are dropped.
    pub fn close(&self) {
        set_reason(&self.closed, CloseReason::Local);
    }

    /// Waits for the connection to end and says why it did.
    pub async fn closed(&self) -> CloseReason {
        wait_for_reason(self.closed.subscribe()).await
    }
}

/// Receives complete messages. Dropping it ends the connection.
pub struct LinkReceiver {
    inbox: mpsc::Receiver<(Channel, Vec<u8>)>,
}

impl LinkReceiver {
    /// The next message, or `None` once the connection has ended.
    pub async fn recv(&mut self) -> Option<(Channel, Vec<u8>)> {
        self.inbox.recv().await
    }
}

/// Starts exchanging messages. Must be called inside a Tokio runtime.
pub fn start<S>(secured: Secured<S>, options: LinkOptions) -> (LinkSender, LinkReceiver)
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let peer = secured.peer();
    let Secured { stream, transport, .. } = secured;
    let (control, control_out) = mpsc::channel(256);
    // About a second of somebody's voice. What is older is no longer worth hearing.
    let (voice, voice_out) = mpsc::channel(24);
    // One picture waits while another is sent. More would only add delay.
    let (media, media_out) = mpsc::channel(1);
    let (bulk, bulk_out) = mpsc::channel(4);
    let (inbox_in, inbox) = mpsc::channel(64);
    let closed = Arc::new(watch::Sender::new(None));

    let queues = [control, voice, media, bulk];
    let sender = LinkSender { peer, queues, closed: Arc::clone(&closed) };
    let local_close = wait_for_reason(closed.subscribe());
    let is_closed = closed.subscribe();
    tokio::spawn(async move {
        let (reader, writer) = tokio::io::split(stream);
        let queues = [control_out, voice_out, media_out, bulk_out];
        let reason = tokio::select! {
            reason = local_close => reason,
            reason = read_loop(reader, &transport, inbox_in, &is_closed, options) => reason,
            reason = write_loop(writer, &transport, queues, &is_closed, options) => reason,
        };
        tracing::debug!(?peer, ?reason, "link closed");
        set_reason(&closed, reason);
    });
    (sender, LinkReceiver { inbox })
}

/// Records why the link ended. The first reason wins.
fn set_reason(closed: &watch::Sender<Option<CloseReason>>, reason: CloseReason) {
    closed.send_if_modified(|current| {
        let first = current.is_none();
        current.get_or_insert(reason);
        first
    });
}

async fn wait_for_reason(mut closed: watch::Receiver<Option<CloseReason>>) -> CloseReason {
    match closed.wait_for(Option::is_some).await {
        Ok(reason) => reason.unwrap_or(CloseReason::Local),
        Err(_) => CloseReason::Local,
    }
}

/// While there is always something to read or write, nothing else in the same task gets
/// a turn for a while. So both loops look for themselves whether the link was closed.
type IsClosed = watch::Receiver<Option<CloseReason>>;

async fn read_loop(
    reader: impl AsyncRead + Unpin,
    transport: &StatelessTransportState,
    inbox: mpsc::Sender<(Channel, Vec<u8>)>,
    is_closed: &IsClosed,
    options: LinkOptions,
) -> CloseReason {
    let mut reader = BufReader::with_capacity(64 * 1024, reader);
    let mut sealed = vec![0u8; MAX_SEALED];
    let mut chunk = vec![0u8; MAX_SEALED];
    let mut parts = Reassembler::default();
    for nonce in 0u64.. {
        let size = tokio::select! {
            () = inbox.closed() => return CloseReason::Local,
            read = timeout(options.silence_limit, read_sealed(&mut reader, &mut sealed)) => match read {
                Err(_) => return CloseReason::Silent,
                Ok(Err(error)) => return read_failure(&error),
                Ok(Ok(size)) => size,
            },
        };
        if is_closed.borrow().is_some() {
            return CloseReason::Local;
        }
        let Ok(length) = transport.read_message(nonce, &sealed[..size], &mut chunk) else {
            return CloseReason::Corrupt;
        };
        if length == 0 {
            continue; // A heartbeat.
        }
        match parts.push(&chunk[..length]) {
            Ok(None) => {}
            Ok(Some(message)) => {
                if inbox.send(message).await.is_err() {
                    return CloseReason::Local;
                }
            }
            Err(_) => return CloseReason::Corrupt,
        }
    }
    CloseReason::Local
}

fn read_failure(error: &io::Error) -> CloseReason {
    match error.kind() {
        io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset => CloseReason::PeerClosed,
        io::ErrorKind::InvalidData => CloseReason::Corrupt,
        kind => CloseReason::Network(kind),
    }
}

async fn read_sealed(
    reader: &mut (impl AsyncRead + Unpin),
    sealed: &mut [u8],
) -> io::Result<usize> {
    let size = usize::from(reader.read_u16().await?);
    let body = sealed.get_mut(..size).ok_or(io::ErrorKind::InvalidData)?;
    reader.read_exact(body).await?;
    Ok(size)
}

async fn write_loop(
    mut writer: impl AsyncWrite + Unpin,
    transport: &StatelessTransportState,
    mut queues: [mpsc::Receiver<Outgoing>; CHANNELS],
    is_closed: &IsClosed,
    options: LinkOptions,
) -> CloseReason {
    let mut active: [Option<Outgoing>; CHANNELS] = [const { None }; CHANNELS];
    let mut chunk = Vec::with_capacity(MAX_CHUNK);
    let mut wire = vec![0u8; 2 + MAX_SEALED];
    for nonce in 0u64.. {
        next_chunk(&mut queues, &mut active, &mut chunk, options.heartbeat).await;
        if is_closed.borrow().is_some() {
            return CloseReason::Local;
        }
        let Ok(size) = transport.write_message(nonce, &chunk, &mut wire[2..]) else {
            return CloseReason::Corrupt;
        };
        wire[..2].copy_from_slice(&(size as u16).to_be_bytes());
        let write = async {
            writer.write_all(&wire[..2 + size]).await?;
            writer.flush().await
        };
        match timeout(options.silence_limit, write).await {
            Err(_) => return CloseReason::Silent,
            Ok(Err(error)) => return write_failure(&error),
            Ok(Ok(())) => {}
        }
    }
    CloseReason::Local
}

fn write_failure(error: &io::Error) -> CloseReason {
    match error.kind() {
        io::ErrorKind::BrokenPipe
        | io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted => CloseReason::PeerClosed,
        kind => CloseReason::Network(kind),
    }
}

/// Fills `chunk` from the most urgent message, or leaves it empty as a heartbeat
/// if nothing needs sending for a while.
async fn next_chunk(
    queues: &mut [mpsc::Receiver<Outgoing>; CHANNELS],
    active: &mut [Option<Outgoing>; CHANNELS],
    chunk: &mut Vec<u8>,
    heartbeat: Duration,
) {
    chunk.clear();
    loop {
        for (slot, queue) in active.iter_mut().zip(queues.iter_mut()) {
            if slot.is_none() {
                *slot = queue.try_recv().ok();
            }
        }
        if let Some(slot) = active.iter_mut().find(|slot| slot.is_some()) {
            if slot.as_mut().is_some_and(|outgoing| outgoing.next_chunk(chunk)) {
                *slot = None;
            }
            return;
        }
        let [control, voice, media, bulk] = &mut *queues;
        tokio::select! {
            biased;
            Some(message) = control.recv() => active[Channel::Control as usize] = Some(message),
            Some(message) = voice.recv() => active[Channel::Voice as usize] = Some(message),
            Some(message) = media.recv() => active[Channel::Media as usize] = Some(message),
            Some(message) = bulk.recv() => active[Channel::Bulk as usize] = Some(message),
            () = sleep(heartbeat) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{DuplexStream, duplex};

    use super::*;
    use crate::{Identity, accept, connect};

    type Side = (LinkSender, LinkReceiver);

    async fn secure_pair(buffer: usize) -> (Secured<DuplexStream>, Secured<DuplexStream>) {
        let (teacher, student) = (Identity::generate().unwrap(), Identity::generate().unwrap());
        let (a, b) = duplex(buffer);
        let (a, b) = tokio::join!(connect(a, &teacher, None), accept(b, &student));
        (a.unwrap(), b.unwrap())
    }

    async fn pair(buffer: usize) -> (Side, Side) {
        let (a, b) = secure_pair(buffer).await;
        (start(a, LinkOptions::default()), start(b, LinkOptions::default()))
    }

    #[tokio::test]
    async fn messages_of_every_size_arrive_whole_and_in_order() {
        let ((tx, _keep), (_tx, mut rx)) = pair(64 * 1024).await;
        let sizes = [0, 1, 16 * 1024, 16 * 1024 + 1, 700_000];
        let sending = async {
            for size in sizes {
                tx.send(Channel::Media, vec![size as u8; size]).await.unwrap();
            }
        };
        let receiving = async {
            for size in sizes {
                let (channel, message) = rx.recv().await.unwrap();
                assert_eq!((channel, message.len()), (Channel::Media, size));
                assert!(message.iter().all(|b| *b == size as u8));
            }
        };
        tokio::join!(sending, receiving);
    }

    #[tokio::test]
    async fn a_control_message_overtakes_a_large_picture() {
        let ((tx, _keep), (_tx, mut rx)) = pair(4096).await;
        tx.send(Channel::Media, vec![1; 2_000_000]).await.unwrap();
        tokio::task::yield_now().await;
        tx.send(Channel::Control, &b"release input"[..]).await.unwrap();
        assert_eq!(rx.recv().await.unwrap(), (Channel::Control, b"release input".to_vec()));
        assert_eq!(rx.recv().await.unwrap().0, Channel::Media);
    }

    #[tokio::test]
    async fn a_voice_overtakes_pictures_and_files() {
        let ((tx, _keep), (_tx, mut rx)) = pair(4096).await;
        tx.send(Channel::Bulk, vec![1; 1_000_000]).await.unwrap();
        tx.send(Channel::Media, vec![2; 2_000_000]).await.unwrap();
        tokio::task::yield_now().await;
        for word in 0..3u8 {
            tx.try_send(Channel::Voice, vec![word; 330]).unwrap();
        }
        for word in 0..3u8 {
            assert_eq!(rx.recv().await.unwrap(), (Channel::Voice, vec![word; 330]));
        }
        assert_eq!(rx.recv().await.unwrap().0, Channel::Media);
    }

    #[tokio::test]
    async fn a_slow_reader_makes_pictures_skip_instead_of_pile_up() {
        let ((tx, _keep), (_tx, _rx)) = pair(1024).await;
        let picture = Bytes::from(vec![0; 1_000_000]);
        let sent = (0..50).filter(|_| tx.try_send(Channel::Media, picture.clone()).is_ok()).count();
        assert!(sent <= 2, "{sent} pictures were queued");
        assert!(!tx.has_room(Channel::Media));
        assert!(tx.has_room(Channel::Control));
        assert_eq!(tx.try_send(Channel::Media, picture), Err(SendError::Busy));
    }

    #[tokio::test]
    async fn closing_one_side_is_seen_by_the_other() {
        let ((tx, _keep), (other, mut rx)) = pair(1024).await;
        tx.close();
        assert_eq!(tx.closed().await, CloseReason::Local);
        assert_eq!(rx.recv().await, None);
        assert_eq!(other.closed().await, CloseReason::PeerClosed);
        assert_eq!(other.send(Channel::Control, &b"x"[..]).await, Err(SendError::Closed));
    }

    #[tokio::test]
    async fn closing_does_not_wait_for_what_is_still_to_be_sent() {
        // Which part of a link gets its turn first is left to chance.
        for _ in 0..20 {
            let ((tx, _keep), (_tx, mut rx)) = pair(8_000_000).await;
            for _ in 0..4 {
                tx.send(Channel::Bulk, vec![1; 100_000]).await.unwrap();
            }
            tx.close();
            assert!(rx.recv().await.is_none(), "it went on sending");
        }
    }

    #[tokio::test]
    async fn dropping_the_receiver_ends_the_connection() {
        let ((tx, rx), (other, _keep)) = pair(1024).await;
        drop(rx);
        assert_eq!(tx.closed().await, CloseReason::Local);
        assert_eq!(other.closed().await, CloseReason::PeerClosed);
    }

    #[tokio::test(start_paused = true)]
    async fn heartbeats_keep_an_idle_link_open() {
        let ((tx, _a), (_b, _rx)) = pair(1024).await;
        let outcome = timeout(Duration::from_secs(600), tx.closed()).await;
        assert!(outcome.is_err(), "closed with {outcome:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_link_that_goes_quiet_is_closed_within_the_limit() {
        let (a, silent) = secure_pair(1024).await;
        let (tx, _rx) = start(a, LinkOptions::default());
        let began = tokio::time::Instant::now();
        assert_eq!(tx.closed().await, CloseReason::Silent);
        assert!(began.elapsed() <= Duration::from_secs(9), "{:?}", began.elapsed());
        drop(silent);
    }

    /// Forwards bytes both ways, flipping one bit once `at` bytes have gone from
    /// `from` to `to`.
    async fn tampering_relay(mut from: DuplexStream, mut to: DuplexStream, at: usize) {
        let (mut seen, mut forward, mut back) = (0, [0u8; 512], [0u8; 512]);
        loop {
            tokio::select! {
                Ok(n) = from.read(&mut forward) => {
                    if n == 0 { return; }
                    if (seen..seen + n).contains(&at) {
                        forward[at - seen] ^= 1;
                    }
                    seen += n;
                    if to.write_all(&forward[..n]).await.is_err() { return; }
                }
                Ok(n) = to.read(&mut back) => {
                    if n == 0 || from.write_all(&back[..n]).await.is_err() { return; }
                }
                else => return,
            }
        }
    }

    #[tokio::test]
    async fn a_single_changed_bit_closes_the_link() {
        let (teacher, student) = (Identity::generate().unwrap(), Identity::generate().unwrap());
        let (a, relay_a) = duplex(4096);
        let (b, relay_b) = duplex(4096);
        // The handshake sends 34 + 66 bytes this way, so byte 140 is message data.
        tokio::spawn(tampering_relay(relay_a, relay_b, 140));
        let (a, b) = tokio::join!(connect(a, &teacher, None), accept(b, &student));
        let (tx, _keep) = start(a.unwrap(), LinkOptions::default());
        let (other, mut rx) = start(b.unwrap(), LinkOptions::default());
        tx.send(Channel::Control, vec![5; 200]).await.unwrap();
        assert_eq!(rx.recv().await, None);
        assert_eq!(other.closed().await, CloseReason::Corrupt);
    }
}
