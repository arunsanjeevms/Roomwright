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

pub struct NodeConfig {
    /// How this PC introduces itself, normally the Windows computer name.
    pub name: String,
    /// Holds settings and the action log. On a real PC only administrators and
    /// the service can read it.
    pub folder: PathBuf,
    /// Overrides the address in the settings. Port 0 picks a free one.
    pub listen: Option<SocketAddr>,
    pub media: Capabilities,
    pub dry_run: bool,
}

pub(crate) struct Shared {
    pub(crate) name: String,
    pub(crate) identity: Identity,
    pub(crate) desk: DeskHandle,
    pub(crate) log: ActionWriter,
    pub(crate) media: Capabilities,
    pub(crate) dry_run: bool,
    file: SettingsFile<StudentSettings>,
    settings: Mutex<StudentSettings>,
    active: Mutex<HashMap<PublicKey, (SessionId, LinkSender)>>,
    next_session: AtomicU64,
    /// Dropped after everything above, so once it is gone the action log is on
    /// disk and closed. The core's own count falls to zero before that.
    whole: Arc<()>,
}
