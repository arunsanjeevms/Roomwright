//! One student PC's connection to this console.

use std::{
    collections::HashMap,
    pin::Pin,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use jiff::Timestamp;
use rw_link::{CloseReason, LinkOptions, LinkSender, Secured};
use rw_proto::{
    Capabilities, Command, Hello, InputEvent, LogFilter, Logged, Refusal, Reply, RequestId, Role,
    Rules, ScreenState, SealedCommand, StudentEvent, ToConsole, ToStudent, agree_version, decode,
    encode, frame::Channel,
};
use rw_store::{ActionRecord, Outcome, StoreError};
use tokio::{
    net::TcpStream,
    sync::{mpsc, oneshot},
    time::timeout,
};

use crate::{CAMERA, ConsoleEvent, LinkState, RequestError, console::Shared};

const HELLO_LIMIT: Duration = Duration::from_secs(5);
const REPLY_LIMIT: Duration = Duration::from_secs(15);
/// Files can be large, and drives slow. A PC that is gone is noticed much sooner.
const FILE_LIMIT: Duration = Duration::from_secs(120);

fn next_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

type Pending = HashMap<RequestId, oneshot::Sender<Result<Reply, Refusal>>>;

/// What will come back for a command that is on its way.
pub(crate) type Answer = Pin<Box<dyn Future<Output = Result<Reply, RequestError>> + Send>>;

/// A live connection to one PC. Clones share it.
#[derive(Clone)]
pub(crate) struct Session {
    id: u64,
    name: String,
    sender: LinkSender,
    /// Commands on their way to the link. It has no limit, because dropping one
    /// would be worse than sending it late.
    outbox: mpsc::UnboundedSender<Vec<u8>>,
    /// The same for files, which give way to everything else.
    bulk: mpsc::UnboundedSender<Vec<u8>>,
    pending: Arc<Mutex<Pending>>,
    next_request: Arc<AtomicU32>,
    filter: Arc<Mutex<LogFilter>>,
    capabilities: Capabilities,
    role: Option<Role>,
    /// Who is signed in, as far as the PC has told.
    user: Arc<Mutex<Option<String>>>,
    /// It has told that at least once.
    has_told: Arc<AtomicBool>,
    /// The latest edition of each set of rules that this PC was told of.
    told: Arc<Mutex<HashMap<u64, u32>>>,
}

/// A command that is on its way, in the order it was submitted.
pub(crate) struct Submitted {
    at: Timestamp,
    action: &'static str,
    detail: String,
    logged: Logged,
    id: RequestId,
    limit: Duration,
    answer: Result<oneshot::Receiver<Result<Reply, Refusal>>, RequestError>,
}

/// Passes messages on to the link in their order.
fn outbox(link: LinkSender, channel: Channel) -> mpsc::UnboundedSender<Vec<u8>> {
    let (outbox, mut waiting) = mpsc::unbounded_channel::<Vec<u8>>();
    tokio::spawn(async move {
        while let Some(bytes) = waiting.recv().await {
            if link.send(channel, bytes).await.is_err() {
                return;
            }
        }
    });
    outbox
}

impl Session {
    fn new(hello: &Hello, sender: LinkSender) -> Self {
        Self {
            id: next_number(),
            name: hello.name.clone(),
            outbox: outbox(sender.clone(), Channel::Control),
            bulk: outbox(sender.clone(), Channel::Bulk),
            sender,
            pending: Arc::default(),
            next_request: Arc::default(),
            filter: Arc::default(),
            capabilities: hello.capabilities,
            role: hello.role,
            user: Arc::default(),
            has_told: Arc::default(),
            told: Arc::default(),
        }
    }

    /// Notes that this PC hears of changed rules. Returns whether that is news to it.
    pub(crate) fn will_hear_of(&self, rules: &Rules) -> bool {
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        told.insert(rules.set.id, rules.edition) != Some(rules.edition)
    }

    /// The number of this connection.
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub(crate) fn link(&self) -> LinkSender {
        self.sender.clone()
    }

    pub(crate) fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    /// What this console may do there.
    pub(crate) fn role(&self) -> Option<Role> {
        self.role
    }

    /// Who is signed in there, if anyone.
    pub(crate) fn user(&self) -> Option<String> {
        self.user.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Whether it is known if anyone is signed in there. That takes a moment.
    pub(crate) fn has_told(&self) -> bool {
        self.has_told.load(Ordering::Relaxed)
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
        let mut filter = self.filter.lock().unwrap_or_else(PoisonError::into_inner);
        let logged = filter.sort(command, Instant::now());
        drop(filter);
        let id = RequestId(self.next_request.fetch_add(1, Ordering::Relaxed));
        let answer = self.dispatch(id, command);
        let (action, detail) = (command.audit_name(), command.audit_detail());
        let at = Timestamp::now();
        Submitted { at, action, detail, logged, id, limit: limit(command), answer }
    }

    /// Sends a command whose effect somebody else puts into the log.
    pub(crate) fn ask(&self, command: &Command) -> Answer {
        let id = RequestId(self.next_request.fetch_add(1, Ordering::Relaxed));
        let (session, limit, answer) = (self.clone(), limit(command), self.dispatch(id, command));
        Box::pin(async move { session.wait(id, limit, answer?).await })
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
        let channel = command.channel();
        let command = SealedCommand::new(command).map_err(|e| failed(&e))?;
        let bytes = encode(&ToStudent::Request { id, command }).map_err(|e| failed(&e))?;
        let (reply, answer) = oneshot::channel();
        self.pending().insert(id, reply);
        let outbox = if channel == Channel::Bulk { &self.bulk } else { &self.outbox };
        if outbox.send(bytes).is_err() {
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
        let Submitted { at, action, detail, logged, id, limit, answer } = submitted;
        let result = match answer {
            Ok(answer) => self.wait(id, limit, answer).await,
            Err(error) => Err(error),
        };
        let answered = match &result {
            Ok(reply) => Some(Ok(reply)),
            Err(RequestError::Refused(refusal)) => Some(Err(refusal)),
            Err(_) => None,
        };
        if logged.after(answered) {
            self.record(shared, at, action, detail, &result);
        }
        result
    }

    async fn wait(
        &self,
        id: RequestId,
        limit: Duration,
        answer: oneshot::Receiver<Result<Reply, Refusal>>,
    ) -> Result<Reply, RequestError> {
        let outcome = tokio::select! {
            outcome = timeout(limit, answer) => outcome,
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

    /// What came of it may have been heard before the answer, so the log has the moment
    /// when it was asked for.
    fn record(
        &self,
        shared: &Shared,
        at: Timestamp,
        action: &str,
        detail: String,
        result: &Result<Reply, RequestError>,
    ) {
        let record = ActionRecord {
            actor: shared.settings().display_name.clone(),
            target: self.name.clone(),
            action: action.to_owned(),
            detail,
            outcome: match result {
                Ok(_) => Outcome::Done,
                Err(error) => Outcome::Refused(error.to_string()),
            },
        };
        shared.write_down_at(at, record);
    }
}

fn limit(command: &Command) -> Duration {
    if matches!(command, Command::Files(_)) { FILE_LIMIT } else { REPLY_LIMIT }
}

/// How a connection came to its end.
pub(crate) enum Ended {
    /// It was accepted and served.
    Served,
    /// One side doesn't know the other, or they speak different versions.
    Refused,
    /// The PC took too long to introduce itself.
    TimedOut,
    /// The PC ended the connection without a word, as a very busy one does.
    HungUp,
    /// The PC belongs here, but that couldn't be saved.
    NotSaved(StoreError),
}

/// Checks who connected and serves them until the connection ends. `proven` runs once
/// the PC has been accepted.
pub(crate) async fn serve(
    shared: &Arc<Shared>,
    secured: Secured<TcpStream>,
    address: Option<String>,
    proven: impl FnOnce(),
) -> Ended {
    let (key, binding) = (secured.peer(), *secured.binding());
    let (sender, mut receiver) = rw_link::start(secured, LinkOptions::default());

    let Ok(first) = timeout(HELLO_LIMIT, receiver.recv()).await else {
        sender.close();
        return Ended::TimedOut;
    };
    let hello = match first.and_then(|(_, bytes)| decode(&bytes).ok()) {
        Some(ToConsole::Hello(hello)) => hello,
        other => {
            sender.close();
            let is_stranger = matches!(other, Some(ToConsole::Stranger));
            return if is_stranger { Ended::Refused } else { Ended::HungUp };
        }
    };
    let known = shared.settings().pc(&key).is_some();
    let admitted = known
        || hello.enrolment_proof.is_some_and(|proof| {
            shared.settings().admits(&binding, &key, &proof, Timestamp::now())
        });
    if !admitted {
        tracing::warn!(pc = %hello.name, "refused a PC that isn't enrolled");
        shared.emit(ConsoleEvent::Refused { name: hello.name });
        sender.close();
        return Ended::Refused;
    }
    // Save the PC before greeting it: the greeting makes it delete its token.
    if let Err(error) = shared.remember(key, &hello.name, address, &hello.cards) {
        tracing::error!(%error, "the PC could not be saved");
        sender.close();
        return Ended::NotSaved(error);
    }
    proven();

    let greeting = Hello::new(shared.settings().display_name.clone(), Capabilities::default());
    let compatible = agree_version(hello.min_protocol, hello.max_protocol).is_some();
    let greeted = match encode(&ToStudent::Hello(greeting)) {
        Ok(bytes) => sender.send(Channel::Control, bytes).await.is_ok(),
        Err(_) => false,
    };
    if !compatible {
        tracing::warn!(pc = %hello.name, version = %hello.app_version, "incompatible version");
        let (state, connection) = (LinkState::Incompatible, next_number());
        shared.emit(ConsoleEvent::Link { pc: key, state, connection });
        // The PC hangs up when it reads our version. This is only a safety net.
        let _ = timeout(HELLO_LIMIT, sender.closed()).await;
        sender.close();
        shared.keep_dialling(key);
        return Ended::Refused;
    }
    if !greeted {
        shared.keep_dialling(key);
        return Ended::TimedOut;
    }

    let session = Session::new(&hello, sender);
    if !shared.register(key, &session) {
        session.close();
        return Ended::Refused;
    }
    let connection = session.id;
    shared.emit(ConsoleEvent::Link { pc: key, state: LinkState::Online, connection });
    // Only now, or it would open a second connection next to this one.
    shared.keep_dialling(key);
    shared.ask_for_wall(&key, false);
    shared.ask_for_hold(&key, false);
    shared.ask_for_letters(&key);
    shared.ask_for_share(&key);
    shared.ask_for_voice(&key);
    shared.ask_for_limit(&key, false);
    shared.ask_for_rules(&key);
    shared.ask_for_usage(&key);

    while let Some((_, bytes)) = receiver.recv().await {
        match decode(&bytes) {
            Ok(ToConsole::Reply { id, result }) => {
                if let Some(waiting) = session.pending().remove(&id) {
                    let _ = waiting.send(result);
                }
            }
            // One that was on its way when the student switched the camera off.
            Ok(ToConsole::Media(packet))
                if packet.stream == CAMERA && !shared.may_see(&key, connection) => {}
            Ok(ToConsole::Media(packet)) => {
                let packet = shared.pass_on(&key, packet);
                if let Some(packet) = packet.and_then(|packet| shared.record(&key, packet)) {
                    (shared.media)(key, connection, packet);
                }
            }
            Ok(ToConsole::Event(StudentEvent::Status(mut status))) => {
                status.teachers.retain(|teacher| teacher.console != shared.identity.public());
                let has_user = status.screen != ScreenState::NoUser;
                let user = has_user.then(|| status.user.clone().unwrap_or_default());
                let mut known = session.user.lock().unwrap_or_else(PoisonError::into_inner);
                let has_arrived = known.is_none() && user.is_some();
                let is_news = *known != user;
                *known = user;
                drop(known);
                if has_arrived {
                    shared.moves.someone_arrived();
                }
                if !session.has_told.swap(true, Ordering::Relaxed) || is_news {
                    shared.tend_recordings();
                }
                shared.emit(ConsoleEvent::Status { pc: key, status });
            }
            Ok(ToConsole::Event(StudentEvent::HandRaised(raised))) => {
                shared.emit(ConsoleEvent::Hand { pc: key, raised });
            }
            Ok(ToConsole::Event(StudentEvent::Closed(id))) => {
                shared.emit(ConsoleEvent::Closed { pc: key, id });
            }
            Ok(ToConsole::Event(StudentEvent::Answered { id, answer })) => {
                shared.emit(ConsoleEvent::Answered { pc: key, id, answer });
            }
            Ok(ToConsole::Event(StudentEvent::Share(event))) => {
                shared.heard_about_share(&key, event);
            }
            Ok(ToConsole::Voice(packet)) => shared.heard_student(&key, &packet),
            Ok(ToConsole::Event(StudentEvent::Voice(event))) => {
                shared.heard_about_voice(&key, event);
            }
            Ok(ToConsole::Event(StudentEvent::Camera(event))) => {
                shared.heard_about_camera(&key, event);
            }
            Ok(ToConsole::Event(StudentEvent::Power(state))) => {
                shared.emit(ConsoleEvent::Power { pc: key, state });
            }
            Ok(ToConsole::Event(StudentEvent::Terminal(event))) => {
                shared.emit(ConsoleEvent::Terminal { pc: key, event });
            }
            Ok(ToConsole::Event(StudentEvent::Rules(state))) => {
                shared.heard_about_rules(key, state);
            }
            Ok(ToConsole::Event(StudentEvent::Usage(state))) => {
                shared.heard_about_usage(key, state);
            }
            // Its hardware is the server's, which has its own list.
            Ok(ToConsole::Event(StudentEvent::Equipment(_))) if shared.is_workplace(&key) => {}
            Ok(ToConsole::Event(StudentEvent::Equipment(state))) => {
                shared.heard_about_equipment(key, state);
            }
            Ok(ToConsole::Event(StudentEvent::Workplaces(there))) => {
                shared.heard_about_workplaces(key, &there);
            }
            Ok(ToConsole::Event(StudentEvent::Blocked(what))) => {
                shared.emit(ConsoleEvent::Blocked { pc: key, what });
            }
            Ok(ToConsole::Hello(_) | ToConsole::Stranger | ToConsole::Pong(_)) => {}
            Err(error) => tracing::warn!(%error, "ignored a message that could not be read"),
        }
    }

    // A newer connection from the same PC may already have taken over.
    let was_current = {
        let mut sessions = shared.sessions();
        let current = sessions.get(&key).is_some_and(|s| s.id == session.id);
        if current {
            sessions.remove(&key);
        }
        current
    };
    shared.left_share(&key, connection, was_current);
    shared.left_voice(&key, connection, was_current);
    shared.left_camera(&key, connection);
    if was_current {
        shared.left_recording(&key);
        shared.stockroom.was_here(&key);
        shared.emit(ConsoleEvent::Link { pc: key, state: LinkState::Offline, connection });
    }
    Ended::Served
}
