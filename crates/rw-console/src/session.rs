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

impl Session {
    fn new(name: String, sender: LinkSender) -> Self {
        let (outbox, mut waiting) = mpsc::unbounded_channel::<Vec<u8>>();
        let link = sender.clone();
        tokio::spawn(async move {
            while let Some(bytes) = waiting.recv().await {
                if link.send(Channel::Control, bytes).await.is_err() {
                    return;
                }
            }
        });
        Self {
            id: NEXT_SESSION.fetch_add(1, Ordering::Relaxed),
            name,
            sender,
            outbox,
            pending: Arc::default(),
            next_request: Arc::default(),
            wall_logged: Arc::default(),
        }
    }

    pub(crate) fn close(&self) {
        self.sender.close();
    }

    pub(crate) async fn closed(&self) -> CloseReason {
        self.sender.closed().await
    }

    /// Sends a command without waiting. Commands arrive in the order of these
    /// calls, so "stop" can never overtake "start".
    pub(crate) fn submit(&self, command: &Command) -> Submitted {
        let logged = match command {
            // Scrolling changes the wall all the time. Once per connection says it.
            Command::Look(LookCommand::WatchWall(_)) => {
                !self.wall_logged.swap(true, Ordering::Relaxed)
            }
            command => !command.is_routine(),
        };
        let id = RequestId(self.next_request.fetch_add(1, Ordering::Relaxed));
        let answer = self.dispatch(id, command);
        Submitted { action: command.audit_name(), logged, id, answer }
    }

    /// Sent in order with everything else, and never answered.
    pub(crate) fn input(&self, event: InputEvent) {
        if let Ok(bytes) = encode(&ToStudent::Input(event)) {
            let _ = self.outbox.send(bytes);
        }
    }

    fn dispatch(
        &self,
        id: RequestId,
        command: &Command,
    ) -> Result<oneshot::Receiver<Result<Reply, Refusal>>, RequestError> {
        let failed =
            |e: &dyn std::fmt::Display| RequestError::Refused(Refusal::Failed(e.to_string()));
        let command = SealedCommand::new(command).map_err(|e| failed(&e))?;
        let bytes = encode(&ToStudent::Request { id, command }).map_err(|e| failed(&e))?;
        let (reply, answer) = oneshot::channel();
        self.pending().insert(id, reply);
        if self.outbox.send(bytes).is_err() {
            self.pending().remove(&id);
            return Err(RequestError::Offline);
        }
        Ok(answer)
    }

    /// Waits for the answer to a submitted command and logs how it went.
    pub(crate) async fn finish(
        &self,
        shared: &Shared,
        submitted: Submitted,
    ) -> Result<Reply, RequestError> {
        let Submitted { action, logged, id, answer } = submitted;
        let result = match answer {
            Ok(answer) => self.wait(id, answer).await,
            Err(error) => Err(error),
        };
        if logged {
            self.record(shared, action, &result);
        }
        result
    }

    async fn wait(
        &self,
        id: RequestId,
        answer: oneshot::Receiver<Result<Reply, Refusal>>,
    ) -> Result<Reply, RequestError> {
        let outcome = tokio::select! {
            outcome = timeout(REPLY_LIMIT, answer) => outcome,
            _ = self.sender.closed() => return Err(RequestError::Offline),
        };
        self.pending().remove(&id);
        match outcome {
            Err(_) => Err(RequestError::TimedOut),
            Ok(Err(_)) => Err(RequestError::Offline),
            Ok(Ok(result)) => result.map_err(RequestError::Refused),
        }
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn record(&self, shared: &Shared, action: &str, result: &Result<Reply, RequestError>) {
        let record = ActionRecord {
            actor: shared.settings().display_name.clone(),
            target: self.name.clone(),
            action: action.to_owned(),
            detail: String::new(),
            outcome: match result {
                Ok(_) => Outcome::Done,
                Err(error) => Outcome::Refused(error.to_string()),
            },
        };
        shared.log.write(Timestamp::now(), record);
    }
}
