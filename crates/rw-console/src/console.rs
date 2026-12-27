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

impl ConsoleError {
    /// Whether another program, usually a second console, has the data open.
    pub fn is_in_use(&self) -> bool {
        matches!(self, Self::Store(error) if error.is_in_use())
    }
}

/// Why a request to a PC got no useful answer.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum RequestError {
    #[error("this PC is not connected")]
    Offline,
    #[error("the PC did not answer in time")]
    TimedOut,
    #[error("{0}")]
    Refused(#[from] Refusal),
}

/// Why a PC could not be added.
#[derive(Debug, thiserror::Error)]
pub enum AddError {
    #[error(transparent)]
    Unreachable(#[from] LinkError),
    #[error("that PC is not enrolled with this console")]
    NotEnrolled,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkState {
    #[default]
    Offline,
    Online,
    /// The PC runs a version this console can't talk to.
    Incompatible,
}
