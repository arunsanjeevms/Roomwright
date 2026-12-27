//! Admits consoles to this PC, in whichever direction the network allows.

use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use rw_link::{Backoff, Identity, LinkSender, discover};
use rw_proto::{Capabilities, PublicKey};
use rw_store::{ActionWriter, SettingsFile, StoreError};
use tokio::{
    net::{TcpListener, TcpStream, UdpSocket},
    sync::Semaphore,
    task::JoinSet,
    time::timeout,
};

use crate::{DeskHandle, EnrolledConsole, SessionId, StudentSettings, session};

/// Connections that haven't proved who they are yet. Strangers can use up these
/// places, but no more than that.
const UNPROVEN_LIMIT: usize = 16;
const DIAL_LIMIT: Duration = Duration::from_secs(5);
const CLOSE_LIMIT: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum NodeError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("port {port} could not be opened: {source}")]
    Listen { port: u16, source: io::Error },
}
