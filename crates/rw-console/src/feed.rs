//! Tells another system what happens in the room, as JSON to a web address.
//!
//! Events wait on the disk until the other side has taken them, one after the other. A
//! thread of its own looks after them, so nobody in the room ever waits for the internet.

use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Mutex, Weak,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use data_encoding::HEXLOWER;
use jiff::Timestamp;
use rw_cloud::{Hook, KeptSecret, Problem, Secret, SendError};
use rw_proto::{Blocked, Loss, Part, PublicKey};
use rw_store::{ActionRecord, Outbox, Outcome, RecordedAs, RecordingEntry, StoreError};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::{
    ConsoleEvent, ConsoleHandle, LinkState,
    console::{Shared, lock},
};

const PAUSES: [Duration; 6] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(2 * 60),
    Duration::from_secs(10 * 60),
    Duration::from_secs(30 * 60),
];
/// More than this don't wait. The oldest are left out then.
const MOST: u64 = 5_000;
/// How many events one disk write covers at most.
const BATCH: usize = 256;
/// How often one event is tried that the other side doesn't understand.
const TRIES: u32 = 3;

/// What the other system wants to hear about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventGroup {
    /// PCs that come and go, and who signs in there.
    Presence,
    /// Raised hands, read messages and answered questions, but not what was written.
    Hands,
    /// What the rules have stopped.
    Rules,
    /// Parts that have gone missing.
    Equipment,
    /// Recordings that are finished or have been sent.
    Recordings,
    /// Everything that is in this console's log.
    Actions,
}

impl EventGroup {
    pub const ALL: [Self; 6] = [
        Self::Presence,
        Self::Hands,
        Self::Rules,
        Self::Equipment,
        Self::Recordings,
        Self::Actions,
    ];
}

/// What is told. Where to is kept as a secret, because such an address often lets anyone
/// in who knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FeedSettings {
    pub is_on: bool,
    pub groups: Vec<EventGroup>,
}

/// How things stand.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeedState {
    pub waiting: u64,
    pub told: Option<Timestamp>,
    pub problem: Option<String>,
    /// Events that nobody will hear about, since the console was started.
    pub lost: u64,
}

/// Something that has happened, before it is put into words.
enum News {
    Event(ConsoleEvent),
    Action(ActionRecord),
    Finished(RecordingEntry),
    Sent(RecordingEntry),
}

enum Order {
    News(Timestamp, Box<News>),
    /// Who knows the names of the PCs.
    Names(Weak<Shared>),
    Hook(Option<Arc<Hook>>, Option<String>),
    /// What became of the event with this number.
    Answer(u64, Result<(), SendError>),
    Close,
}

/// The way to the thread that looks after events.
pub(crate) struct Feed {
    orders: Sender<Order>,
    settings: Mutex<FeedSettings>,
    /// The address and what signs the events.
    kept: Mutex<KeptSecret>,
    state: Arc<Mutex<FeedState>>,
}

impl Feed {
    /// `whole` is held until everything is on the drive.
    pub(crate) fn open(
        path: &Path,
        settings: FeedSettings,
        whole: Arc<()>,
    ) -> Result<Self, StoreError> {
        let outbox = Outbox::open(path)?;
        let waiting = outbox.count()?;
        let state = Arc::new(Mutex::new(FeedState { waiting, ..FeedState::default() }));
        let (orders, inbox) = mpsc::channel();
        let desk = Desk {
            outbox,
            hook: None,
            names: Weak::new(),
            users: HashMap::new(),
            online: HashMap::new(),
            is_busy: false,
            failures: 0,
            tries: (0, 0),
            next: Instant::now(),
            state: Arc::clone(&state),
            orders: orders.clone(),
        };
        let started = thread::Builder::new().name("rw-events".into()).spawn(move || {
            desk.work(&inbox);
            drop(whole);
        });
        if let Err(error) = started {
            tracing::error!(%error, "no events are told to other systems");
        }
        Ok(Self { orders, settings: Mutex::new(settings), kept: Mutex::default(), state })
    }

    fn order(&self, order: Order) {
        let _ = self.orders.send(order);
    }

    pub(crate) fn close(&self) {
        self.order(Order::Close);
    }

    fn wants(&self, group: EventGroup) -> bool {
        let settings = lock(&self.settings);
        settings.is_on && settings.groups.contains(&group)
    }

    /// Never waits.
    pub(crate) fn hear(&self, event: &ConsoleEvent) {
        let group = match event {
            ConsoleEvent::Link { .. } | ConsoleEvent::Status { .. } => EventGroup::Presence,
            ConsoleEvent::Hand { .. }
            | ConsoleEvent::Closed { .. }
            | ConsoleEvent::Answered { .. } => EventGroup::Hands,
            ConsoleEvent::Blocked { .. } => EventGroup::Rules,
            ConsoleEvent::Equipment { lost, .. } if !lost.is_empty() => EventGroup::Equipment,
            _ => return,
        };
        if self.wants(group) {
            self.order(Order::News(Timestamp::now(), Box::new(News::Event(event.clone()))));
        }
    }

    pub(crate) fn hear_action(&self, at: Timestamp, record: &ActionRecord) {
        if self.wants(EventGroup::Actions) {
            self.order(Order::News(at, Box::new(News::Action(record.clone()))));
        }
    }

    pub(crate) fn recording_finished(&self, entry: &RecordingEntry) {
        if self.wants(EventGroup::Recordings) {
            self.order(Order::News(Timestamp::now(), Box::new(News::Finished(entry.clone()))));
        }
    }

    pub(crate) fn recording_sent(&self, entry: &RecordingEntry) {
        if self.wants(EventGroup::Recordings) {
            self.order(Order::News(Timestamp::now(), Box::new(News::Sent(entry.clone()))));
        }
    }

    /// Gets ready to tell events, or stops it.
    fn set_up(&self) {
        let is_on = lock(&self.settings).is_on;
        let hook = is_on.then(|| {
            let kept = lock(&self.kept);
            Hook::new(&kept.purpose, &kept.secret)
        });
        self.order(match hook {
            None => Order::Hook(None, None),
            Some(Ok(hook)) => Order::Hook(Some(Arc::new(hook)), None),
            Some(Err(problem)) => Order::Hook(None, Some(problem.to_string())),
        });
    }
}

/// What a teacher writes to students is between them, so nobody else gets to read it.
pub(crate) fn without_letters(mut record: ActionRecord) -> ActionRecord {
    if record.action.starts_with("talk.") || record.action == "help.eyes-up" {
        record.detail.clear();
    }
    record
}

struct Desk {
    outbox: Outbox,
    hook: Option<Arc<Hook>>,
    names: Weak<Shared>,
    /// Who was signed in where, so that only changes are told.
    users: HashMap<PublicKey, Option<String>>,
    /// Whether a PC was connected when we heard of it last.
    online: HashMap<PublicKey, bool>,
    /// An event is on its way.
    is_busy: bool,
    /// How often in a row the other side was the problem.
    failures: u32,
    /// The event that wasn't understood the last time, and how often.
    tries: (u64, u32),
    /// Nothing is told before.
    next: Instant,
    state: Arc<Mutex<FeedState>>,
    orders: Sender<Order>,
}

impl Desk {
    fn work(mut self, inbox: &Receiver<Order>) {
        loop {
            let waits = !self.is_busy && self.hook.is_some() && lock(&self.state).waiting > 0;
            let left = self.next.saturating_duration_since(Instant::now());
            let first = match waits {
                true if left.is_zero() => inbox.try_recv().ok(),
                true => match inbox.recv_timeout(left) {
                    Ok(order) => Some(order),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                false => match inbox.recv() {
                    Ok(order) => Some(order),
                    Err(_) => return,
                },
            };
            let mut events = Vec::new();
            let mut is_over = false;
            for order in first.into_iter().chain(inbox.try_iter()).take(BATCH) {
                match order {
                    Order::News(at, news) => events.extend(self.in_words(at, *news)),
                    Order::Names(names) => self.names = names,
                    Order::Hook(hook, problem) => {
                        if hook.is_none() && problem.is_none() {
                            self.give_up();
                        }
                        self.hook = hook;
                        (self.failures, self.next) = (0, Instant::now());
                        lock(&self.state).problem = problem;
                        self.say_changed();
                    }
                    Order::Answer(number, result) => self.answered(number, result),
                    Order::Close => {
                        is_over = true;
                        break;
                    }
                }
            }
            self.store(&events);
            if is_over {
                return;
            }
            if !self.is_busy && Instant::now() >= self.next {
                self.tell_next();
            }
        }
    }

    /// Nobody wants to hear about what is still waiting.
    fn give_up(&self) {
        if let Err(error) = self.outbox.clear() {
            tracing::error!(%error, "events that nobody wants are still waiting");
        }
        *lock(&self.state) = FeedState::default();
    }

    fn say_changed(&self) {
        if let Some(shared) = self.names.upgrade() {
            shared.emit(ConsoleEvent::FeedChanged);
        }
    }

    fn store(&self, events: &[String]) {
        if events.is_empty() {
            return;
        }
        match self.outbox.add(events, MOST) {
            Ok((waiting, gone)) => {
                let mut state = lock(&self.state);
                state.waiting = waiting;
                state.lost += gone;
            }
            Err(error) => {
                tracing::error!(%error, "events can't be kept until they are told");
                lock(&self.state).lost += events.len() as u64;
            }
        }
    }

    fn tell_next(&mut self) {
        let Some(hook) = self.hook.clone() else { return };
        let (number, event) = match self.outbox.first() {
            Ok(Some(first)) => first,
            Ok(None) => {
                lock(&self.state).waiting = 0;
                return;
            }
            Err(error) => {
                tracing::error!(%error, "events that wait can't be read");
                self.next = Instant::now() + PAUSES[2];
                return;
            }
        };
        let orders = self.orders.clone();
        // It has a thread of its own, so that closing never waits for the internet.
        let started = thread::Builder::new().name("rw-event".into()).spawn(move || {
            let _ = orders.send(Order::Answer(number, hook.send(&id_of(&event), &event)));
        });
        match started {
            Ok(_) => self.is_busy = true,
            Err(_) => self.next = Instant::now() + PAUSES[1],
        }
    }

    fn answered(&mut self, number: u64, result: Result<(), SendError>) {
        self.is_busy = false;
        let had_problem = lock(&self.state).problem.is_some();
        let is_odd = result.as_ref().is_err_and(SendError::is_about_the_file);
        let is_done = match &result {
            Ok(()) => true,
            // It would block all others for ever.
            Err(_) if is_odd => {
                let count = if self.tries.0 == number { self.tries.1 + 1 } else { 1 };
                self.tries = (number, count);
                count >= TRIES
            }
            Err(_) => false,
        };
        let removed = if is_done { self.outbox.remove(number) } else { Ok(()) };
        if let Err(error) = &removed {
            tracing::error!(%error, "an event that was told is still waiting");
        }
        {
            let mut state = lock(&self.state);
            if is_done {
                state.waiting = self.outbox.count().unwrap_or(0);
            }
            match &result {
                Ok(()) => {
                    (state.told, state.problem) = (Some(Timestamp::now()), None);
                    self.failures = 0;
                }
                Err(error) => {
                    tracing::warn!(%error, "an event could not be told");
                    state.lost += u64::from(is_done);
                    state.problem = Some(error.to_string());
                    // The other side is there, and only doesn't like this one.
                    self.failures = if is_odd { 0 } else { self.failures + 1 };
                    let pause = (self.failures.max(1) as usize - 1).min(PAUSES.len() - 1);
                    self.next =
                        Instant::now() + if is_done { Duration::ZERO } else { PAUSES[pause] };
                }
            }
            if removed.is_err() {
                self.next = Instant::now() + PAUSES[2];
            }
        }
        if had_problem != result.is_err() {
            self.say_changed();
        }
    }

    /// What the other side gets to read. `None` if it isn't news.
    fn in_words(&mut self, at: Timestamp, news: News) -> Option<String> {
        let (kind, pc, details) = match news {
            News::Event(event) => self.event_in_words(event)?,
            News::Action(record) => {
                let ActionRecord { actor, target, action, detail, outcome } =
                    without_letters(record);
                let (outcome, reason) = match outcome {
                    Outcome::Done => ("done", None),
                    Outcome::Refused(reason) => ("refused", Some(reason)),
                };
                let details = json!({
                    "teacher": actor, "target": target, "action": action, "detail": detail,
                    "outcome": outcome, "reason": reason,
                });
                ("teacher.action", None, details)
            }
            News::Finished(entry) => {
                ("recording.finished", Some(PublicKey(entry.pc)), recording_in_words(&entry))
            }
            News::Sent(entry) => {
                ("recording.sent", Some(PublicKey(entry.pc)), recording_in_words(&entry))
            }
        };
        Some(self.envelope(at, kind, pc, &details))
    }

    fn event_in_words(
        &mut self,
        event: ConsoleEvent,
    ) -> Option<(&'static str, Option<PublicKey>, Value)> {
        let nothing = json!({});
        Some(match event {
            ConsoleEvent::Link { pc, state, .. } => {
                let is_here = state == LinkState::Online;
                // A new connection may take over from an old one without a gap.
                if self.online.insert(pc, is_here) == Some(is_here) {
                    return None;
                }
                (if is_here { "pc.connected" } else { "pc.disconnected" }, Some(pc), nothing)
            }
            ConsoleEvent::Status { pc, status } => {
                let before = self.users.insert(pc, status.user.clone()).flatten();
                match (before, status.user) {
                    (before, now) if before == now => return None,
                    (_, Some(user)) => ("user.signed_in", Some(pc), json!({ "user": user })),
                    (user, None) => ("user.signed_out", Some(pc), json!({ "user": user })),
                }
            }
            ConsoleEvent::Hand { pc, raised: true } => ("hand.raised", Some(pc), nothing),
            ConsoleEvent::Hand { pc, raised: false } => ("hand.lowered", Some(pc), nothing),
            ConsoleEvent::Closed { pc, .. } => ("message.read", Some(pc), nothing),
            ConsoleEvent::Answered { pc, .. } => ("question.answered", Some(pc), nothing),
            ConsoleEvent::Blocked { pc, what } => {
                let (kind, name) = match what {
                    Blocked::Program(name) => ("program", name),
                    Blocked::Site(name) => ("site", name),
                    Blocked::Word(name) => ("word", name),
                };
                ("rules.blocked", Some(pc), json!({ "kind": kind, "name": name }))
            }
            ConsoleEvent::Equipment { pc, lost } => {
                let parts: Vec<_> = lost.iter().map(part_in_words).collect();
                ("equipment.missing", Some(pc), json!({ "parts": parts }))
            }
            _ => return None,
        })
    }

    fn envelope(
        &self,
        at: Timestamp,
        kind: &str,
        pc: Option<PublicKey>,
        details: &Value,
    ) -> String {
        let (mut school, mut teacher, mut known) = (String::new(), String::new(), None);
        let mut user = None;
        if let Some(shared) = self.names.upgrade() {
            user = pc.and_then(|pc| shared.sessions().get(&pc)?.user());
            let settings = shared.settings();
            school.clone_from(&settings.school);
            teacher.clone_from(&settings.display_name);
            known = pc.and_then(|pc| settings.pc(&pc).cloned());
        }
        let pc = pc.map(|key| {
            let known = known.as_ref();
            json!({
                "id": HEXLOWER.encode(&key.0[..8]),
                "name": known.map(|pc| pc.name.as_str()),
                "label": known.map(|pc| pc.label()),
                "group": known.map(|pc| pc.group.as_slice()),
                "user": user,
            })
        });
        envelope(at, kind, (&school, &teacher), pc.as_ref(), details)
    }
}

fn envelope(
    at: Timestamp,
    kind: &str,
    (school, teacher): (&str, &str),
    pc: Option<&Value>,
    details: &Value,
) -> String {
    let mut id = [0; 16];
    // Without chance, the time still tells most events apart.
    if getrandom::fill(&mut id).is_err() {
        id[..8].copy_from_slice(&at.as_microsecond().to_be_bytes());
    }
    json!({
        "id": format!("evt_{}", HEXLOWER.encode(&id)),
        "type": kind,
        "at": at.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
        "school": school,
        "console": teacher,
        "pc": pc,
        "details": details,
    })
    .to_string()
}

fn id_of(event: &str) -> String {
    let event = serde_json::from_str::<Value>(event).unwrap_or_default();
    event["id"].as_str().unwrap_or_default().to_owned()
}

fn part_in_words((part, loss): &(Part, Loss)) -> Value {
    let moment = |ms: i64| Timestamp::from_millisecond(ms).map(|at| at.to_string()).ok();
    json!({
        "kind": format!("{:?}", part.kind).to_lowercase(),
        "name": part.name,
        "serial": part.serial,
        "place": part.place,
        "last_seen": moment(loss.last_seen),
        "noticed": moment(loss.noticed),
    })
}

fn recording_in_words(entry: &RecordingEntry) -> Value {
    let began = Timestamp::from_millisecond(entry.began).unwrap_or_default();
    json!({
        "of": entry.name,
        "user": entry.user,
        "kind": match entry.what {
            RecordedAs::Film => "film",
            RecordedAs::Pictures => "pictures",
            RecordedAs::Voices => "conversation",
        },
        "file": entry.path.file_name().map(|name| name.to_string_lossy()),
        "began": began.to_string(),
        "seconds": entry.length.map(|length| length / 1000),
        "bytes": entry.bytes,
        "encrypted": entry.is_sealed,
    })
}

impl Shared {
    /// From now on, events have names in them.
    pub(crate) fn keep_feed(self: &Arc<Self>) {
        self.feed.order(Order::Names(Arc::downgrade(self)));
    }
}

impl ConsoleHandle {
    /// Changes what is told and where. Returns what has to be kept.
    pub fn set_feed(
        &self,
        settings: FeedSettings,
        address: &str,
        secret: Option<Secret>,
    ) -> Result<KeptSecret, StoreError> {
        self.shared.change(|all| all.feed = settings.clone())?;
        let feed = &self.shared.feed;
        *lock(&feed.settings) = settings;
        let kept = {
            let mut kept = lock(&feed.kept);
            kept.purpose = address.trim().to_owned();
            if let Some(secret) = secret {
                kept.secret = secret;
            }
            kept.clone()
        };
        feed.set_up();
        Ok(kept)
    }

    /// Hands over the address and the secret that were kept since the last time.
    pub fn set_feed_secret(&self, kept: KeptSecret) {
        *lock(&self.shared.feed.kept) = kept;
        self.shared.feed.set_up();
    }

    /// The address and the secret.
    pub fn feed_secret(&self) -> KeptSecret {
        lock(&self.shared.feed.kept).clone()
    }

    pub fn feed(&self) -> FeedState {
        lock(&self.shared.feed.state).clone()
    }

    /// Tells this address that it's a test, and nothing else.
    pub fn try_feed(
        &self,
        address: &str,
        secret: &Secret,
    ) -> impl Future<Output = Result<(), String>> + Send + use<> {
        let hook = Hook::new(address, secret).map_err(|problem: Problem| problem.to_string());
        let event = {
            let settings = self.shared.settings();
            let who = (settings.school.as_str(), settings.display_name.as_str());
            envelope(Timestamp::now(), "test", who, None, &json!({}))
        };
        async move {
            let hook = hook?;
            let (tell, told) = oneshot::channel();
            thread::spawn(move || {
                let told = hook.send(&id_of(&event), &event);
                let _ = tell.send(told.map_err(|error| error.to_string()));
            });
            told.await.unwrap_or_else(|_| Err("it was interrupted".to_owned()))
        }
    }
}
