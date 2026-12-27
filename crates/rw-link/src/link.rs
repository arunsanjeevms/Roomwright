//! A running connection. It sends the most urgent message first, notices when
//! the other side goes quiet, and records why it ended.

use std::{io, sync::Arc, time::Duration};

use bytes::Bytes;
use rw_proto::{
    PublicKey,
    frame::{Channel, FrameError, MAX_CHUNK, Outgoing, Reassembler},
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
    queues: [mpsc::Sender<Outgoing>; 3],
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
