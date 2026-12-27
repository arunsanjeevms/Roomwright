//! One student PC's connection to this console.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::Duration,
};

use jiff::Timestamp;
use rw_link::{CloseReason, LinkOptions, LinkSender, Secured};
use rw_proto::{
    Capabilities, Command, Hello, InputEvent, LookCommand, Refusal, Reply, RequestId,
    SealedCommand, StudentEvent, ToConsole, ToStudent, agree_version, decode, encode,
    frame::Channel,
};
use rw_store::{ActionRecord, Outcome};
use tokio::{
    net::TcpStream,
    sync::{mpsc, oneshot},
    time::timeout,
};

use crate::{ConsoleEvent, LinkState, RequestError, console::Shared};

const HELLO_LIMIT: Duration = Duration::from_secs(5);
const REPLY_LIMIT: Duration = Duration::from_secs(15);

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

type Pending = HashMap<RequestId, oneshot::Sender<Result<Reply, Refusal>>>;

/// A live connection to one PC. Clones share it.
#[derive(Clone)]
pub(crate) struct Session {
    id: u64,
    name: String,
    sender: LinkSender,
    /// Commands on their way to the link. It has no limit, because dropping one
    /// would be worse than sending it late.
    outbox: mpsc::UnboundedSender<Vec<u8>>,
    pending: Arc<Mutex<Pending>>,
    next_request: Arc<AtomicU32>,
    wall_logged: Arc<AtomicBool>,
}

/// A command that is on its way, in the order it was submitted.
pub(crate) struct Submitted {
    action: &'static str,
    logged: bool,
    id: RequestId,
    answer: Result<oneshot::Receiver<Result<Reply, Refusal>>, RequestError>,
}
