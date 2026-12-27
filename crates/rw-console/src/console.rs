use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use jiff::{Timestamp, ToSpan};
use rw_link::{Backoff, EnrolmentFile, Identity, LinkError};
use rw_proto::{
    Answer, Command, HelpCommand, Hold, InputEvent, LookCommand, MediaPacket, MessageId, PublicKey,
    Refusal, Reply, Role, StudentStatus, WallOptions,
};
use rw_store::{ActionWriter, LoggedAction, SettingsFile, StoreError};
use tokio::{
    net::{TcpListener, TcpStream},
    runtime::Handle,
    sync::{Semaphore, mpsc},
    task::{AbortHandle, JoinSet},
    time::timeout,
};

use crate::{
    ConsoleSettings, Enrolment, KnownPc,
    session::{self, Session},
};

const DIAL_LIMIT: Duration = Duration::from_secs(5);
const UNPROVEN_LIMIT: usize = 32;
const CLOSE_LIMIT: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum ConsoleError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Link(#[from] LinkError),
    #[error("port {port} could not be opened: {source}")]
    Listen { port: u16, source: io::Error },
    #[error("this enrolment period is not valid")]
    BadPeriod,
}
