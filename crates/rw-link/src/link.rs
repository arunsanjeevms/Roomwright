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
