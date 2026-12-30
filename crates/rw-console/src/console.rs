use std::{
    collections::HashMap,
    io,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use jiff::{Timestamp, ToSpan, tz::TimeZone};
use rw_link::{Backoff, EnrolmentFile, Identity, LinkError};
use rw_policy::password::PasswordError;
use rw_proto::{
    Answer, Blocked, CallId, CameraId, Capabilities, Command, HardwareAddress, HelpCommand, Hold,
    InputEvent, Letter, LookCommand, Loss, MediaPacket, MessageId, Part, PowerState, PublicKey,
    Refusal, Reply, Role, RulesState, RunCommand, ShareCommand, ShareEvent, StreamId,
    StudentStatus, TalkCommand, TerminalEvent, WallOptions,
};
use rw_store::{ActionRecord, ActionWriter, LoggedAction, Outcome, SettingsFile, StoreError};
use tokio::{
    net::{TcpListener, TcpStream},
    runtime::Handle,
    sync::{Semaphore, mpsc},
    task::{AbortHandle, JoinSet},
    time::timeout,
};

use crate::{
    CallEnd, ConsoleSettings, Enrolment, KnownPc, Seat, ShareLook, ShareSource, Sharing, Sound,
    camera::{CameraEnd, Lens},
    equipment::Stockroom,
    feed::Feed,
    files::Moves,
    history::HistoryDesk,
    recording::{Recordings, Room},
    sending::SendingDesk,
    session::{self, Ended, Session},
    share::Show,
    usage::UsageDesk,
    voice::{Levels, Line},
    wake,
};

const DIAL_LIMIT: Duration = Duration::from_secs(5);
const UNPROVEN_LIMIT: usize = 32;
const CLOSE_LIMIT: Duration = Duration::from_secs(5);
/// Streams with this number or a higher one are for the class, not for the teacher.
const FIRST_SHARE: u32 = 1_000;
/// Others often join at the same moment, and one complete picture does for all.
const GATHER: Duration = Duration::from_millis(50);
const ASK_AGAIN: Duration = Duration::from_secs(1);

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
    #[error(transparent)]
    Password(#[from] PasswordError),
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
    #[error("that PC answered, but hung up again. It may be very busy or just starting")]
    HungUp,
    #[error("the PC could not be saved: {0}")]
    NotSaved(#[from] StoreError),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkState {
    #[default]
    Offline,
    Online,
    /// The PC runs a version this console can't talk to.
    Incompatible,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ConsoleEvent {
    /// A PC joined, or its details changed.
    PcChanged(PublicKey),
    Link {
        pc: PublicKey,
        state: LinkState,
        /// A PC gets a new, higher number each time it connects.
        connection: u64,
    },
    Status {
        pc: PublicKey,
        status: StudentStatus,
    },
    Hand {
        pc: PublicKey,
        raised: bool,
    },
    /// The student closed a message, so they have read it.
    Closed {
        pc: PublicKey,
        id: MessageId,
    },
    Answered {
        pc: PublicKey,
        id: MessageId,
        answer: Answer,
    },
    /// A PC didn't do what it was asked, and nobody waited for its answer. The
    /// action has its name from the log.
    Failed {
        pc: PublicKey,
        action: &'static str,
        reason: String,
    },
    /// A command line that this console has open there wrote something, or ended.
    /// Whoever takes in what it wrote has to say so with `TerminalCommand::Seen`.
    Terminal {
        pc: PublicKey,
        event: TerminalEvent,
    },
    /// A countdown started on this PC, was called off, or came to nothing.
    Power {
        pc: PublicKey,
        state: PowerState,
    },
    /// How things stand with the rules of this PC. It comes with every connection.
    Rules {
        pc: PublicKey,
        state: RulesState,
    },
    /// The student tried something that the rules don't allow.
    Blocked {
        pc: PublicKey,
        what: Blocked,
    },
    /// A recording is on its way to the storage outside the room, has arrived there or
    /// got stuck. [`ConsoleHandle::sending`] says how things stand.
    SendingChanged,
    /// Another system can be told about events again, or no longer.
    /// [`ConsoleHandle::feed`] says how things stand.
    FeedChanged,
    /// How things stand with the history that several consoles share has changed.
    HistoryChanged,
    /// Someone joined or left the shared screen, or it ended.
    /// [`ConsoleHandle::sharing`] says how things stand.
    ShareChanged,
    /// Files are on their way, have arrived or got stuck. [`ConsoleHandle::transfers`]
    /// says how things stand.
    TransferChanged,
    /// What the student who may use the teacher's screen does there.
    SharedInput {
        pc: PublicKey,
        event: InputEvent,
    },
    /// A recording began or ended, or something keeps it from being written.
    /// [`ConsoleHandle::recording_now`] says how things stand.
    RecordingChanged,
    /// The teacher speaks or no longer does, somebody hears it or can't, or a call goes
    /// on. [`ConsoleHandle::voice`] says how things stand.
    VoiceChanged,
    /// A call is over, and it wasn't the teacher who hung up.
    CallEnded {
        pc: PublicKey,
        why: CallEnd,
    },
    /// Somebody was asked for their camera, or it went on or off.
    /// [`ConsoleHandle::cameras`] says how things stand.
    CamerasChanged,
    /// A camera is off again or never went on, and the teacher didn't want that.
    CameraEnded {
        pc: PublicKey,
        why: CameraEnd,
    },
    /// New notes about how PCs are used have arrived, or a PC notes something else now.
    UsageChanged,
    /// A PC has told what hardware it has. [`ConsoleHandle::equipment`] says how things
    /// stand.
    Equipment {
        pc: PublicKey,
        /// What has gone missing since this console heard of it last.
        lost: Vec<(Part, Loss)>,
    },
    /// A PC tried to connect but isn't enrolled with this console.
    Refused {
        name: String,
    },
    /// The console works, but PCs can't connect to it.
    NotListening {
        reason: String,
    },
}

/// Receives every picture packet, with the number of the connection it came in on.
/// It is called from network tasks, so it must hand the work on instead of doing
/// it there.
pub type MediaHandler = Arc<dyn Fn(PublicKey, u64, MediaPacket) + Send + Sync>;

pub struct ConsoleConfig {
    pub folder: PathBuf,
    /// Overrides the address in the settings. Port 0 picks a free one.
    pub listen: Option<SocketAddr>,
    /// Where recordings go, unless the teacher has chosen another folder.
    pub recordings: PathBuf,
    /// Recording stops before a drive is full.
    pub room: Room,
    /// What the teacher speaks into and hears students from.
    pub sound: Sound,
    /// Files are named after the time here.
    pub zone: TimeZone,
    /// A program that begins with [`rw_cloud::answer_if_asked`]. OpenSSH starts it to get
    /// a password.
    pub asker: PathBuf,
}

impl ConsoleConfig {
    /// Keeps everything in one folder and listens as the settings say.
    pub fn new(folder: PathBuf) -> Self {
        Self {
            recordings: folder.join("Recordings"),
            folder,
            listen: None,
            room: Arc::new(|_| None),
            sound: Sound::none(),
            zone: TimeZone::system(),
            asker: std::env::current_exe().unwrap_or_default(),
        }
    }
}

/// What a PC has to hear about messages and questions when it comes back.
#[derive(Default)]
struct Letters {
    /// They stay on the student's screen until they are withdrawn.
    staying: Vec<Letter>,
    /// The PC hasn't confirmed yet that they are gone.
    withdrawn: Vec<MessageId>,
}

pub(crate) struct Shared {
    pub(crate) identity: Identity,
    pub(crate) events: mpsc::UnboundedSender<ConsoleEvent>,
    pub(crate) media: MediaHandler,
    pub(crate) log: ActionWriter,
    file: SettingsFile<ConsoleSettings>,
    settings: Mutex<ConsoleSettings>,
    /// How often the settings have been changed. It only grows while they are locked.
    changes: AtomicU64,
    /// Up to which change the file has them.
    saved: Mutex<u64>,
    sessions: Mutex<HashMap<PublicKey, Session>>,
    /// The wall picture wanted from each PC. It is asked for again whenever the
    /// PC reconnects.
    walls: Mutex<HashMap<PublicKey, WallOptions>>,
    /// What this console keeps in place. A PC lets go when the connection ends,
    /// so it is asked for again as well.
    holds: Mutex<HashMap<PublicKey, Hold>>,
    letters: Mutex<HashMap<PublicKey, Letters>>,
    /// How loud each PC may be at most.
    limits: Mutex<HashMap<PublicKey, u8>>,
    /// What each PC last said about its rules.
    pub(crate) in_place: Mutex<HashMap<PublicKey, RulesState>>,
    /// The screen that is on show. There is only one at a time.
    share: Mutex<Option<Show>>,
    next_share: AtomicU32,
    /// The teacher's voice. It goes one way at a time too.
    pub(crate) voice: Mutex<Option<Line>>,
    /// The students who are seen, or have been asked.
    pub(crate) cameras: Mutex<HashMap<PublicKey, Lens>>,
    next_camera: AtomicU32,
    next_call: AtomicU32,
    pub(crate) levels: Arc<Levels>,
    pub(crate) sound: Sound,
    pub(crate) moves: Moves,
    pub(crate) recordings: Recordings,
    pub(crate) sending: SendingDesk,
    pub(crate) feed: Feed,
    pub(crate) usage: UsageDesk,
    pub(crate) history: HistoryDesk,
    pub(crate) stockroom: Stockroom,
    dialling: Mutex<HashMap<PublicKey, AbortHandle>>,
    waking: Mutex<HashMap<PublicKey, AbortHandle>>,
    listening: Mutex<Option<(SocketAddr, AbortHandle)>>,
    /// Set before the lists above are emptied, and checked while they are locked.
    /// Nothing can then slip in and keep a closed console running.
    closing: AtomicBool,
    pub(crate) runtime: Handle,
    /// Dropped after everything above, so once it is gone the action log is on
    /// disk and closed. The core's own count falls to zero before that.
    whole: Arc<()>,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub(crate) fn settings(&self) -> MutexGuard<'_, ConsoleSettings> {
        lock(&self.settings)
    }

    pub(crate) fn sessions(&self) -> MutexGuard<'_, HashMap<PublicKey, Session>> {
        lock(&self.sessions)
    }

    /// Brings a PC in line with the wall picture wanted from it. Holding the lock
    /// while submitting means the PC always ends up with the latest wish, however
    /// this and a reconnection interleave.
    pub(crate) fn ask_for_wall(self: &Arc<Self>, pc: &PublicKey, stop: bool) {
        let walls = lock(&self.walls);
        let look = match walls.get(pc) {
            Some(options) => LookCommand::WatchWall(*options),
            None if stop => LookCommand::StopWall,
            None => return,
        };
        self.send(pc, &Command::Look(look));
        drop(walls);
    }

    /// The same for what is held in place.
    pub(crate) fn ask_for_hold(self: &Arc<Self>, pc: &PublicKey, release: bool) {
        let holds = lock(&self.holds);
        let hold = match holds.get(pc) {
            Some(hold) => hold.clone(),
            None if release => Hold::default(),
            None => return,
        };
        self.send(pc, &Command::Help(HelpCommand::Hold(hold)));
        drop(holds);
    }

    /// And for messages that stay open, and ones that were taken away while the
    /// PC could not hear it.
    pub(crate) fn ask_for_letters(self: &Arc<Self>, pc: &PublicKey) {
        let letters = lock(&self.letters);
        let Some(theirs) = letters.get(pc) else { return };
        for id in &theirs.withdrawn {
            self.send(pc, &Command::Talk(TalkCommand::Withdraw(*id)));
        }
        for letter in &theirs.staying {
            self.send(pc, &Command::Talk(TalkCommand::Send(letter.clone())));
        }
        drop(letters);
    }

    /// The same for how loud it may be.
    pub(crate) fn ask_for_limit(self: &Arc<Self>, pc: &PublicKey, release: bool) {
        let limits = lock(&self.limits);
        let loudest = limits.get(pc).copied();
        if loudest.is_some() || release {
            self.send(pc, &Command::Run(RunCommand::LimitVolume(loudest)));
        }
        drop(limits);
    }

    /// The same for the screen on show, whether this PC watches it or it is its own.
    pub(crate) fn ask_for_share(self: &Arc<Self>, pc: &PublicKey) {
        let mut share = lock(&self.share);
        let Some(show) = share.as_mut() else { return };
        if show.source.student() == Some(*pc) {
            show.relay.codec = None;
            self.ask_for_class_view(show);
        }
        if show.audience.seat(pc).is_some_and(|seat| seat != Seat::Closed) {
            self.show_to(pc, show);
        }
    }

    /// Asks the student whose screen is on show for its pictures, unless they come
    /// in the right form already.
    fn ask_for_class_view(self: &Arc<Self>, show: &mut Show) {
        let ShareSource::Student { pc, monitor, .. } = show.source else { return };
        let Some(can) = self.sessions().get(&pc).map(Session::capabilities) else { return };
        let codec = show.best_codec(can);
        if show.relay.codec.replace(codec) != Some(codec) {
            self.send(&pc, &Command::Look(LookCommand::OpenView(show.view(monitor, codec))));
        }
    }

    fn show_to(self: &Arc<Self>, pc: &PublicKey, show: &Show) {
        let Some(session) = self.sessions().get(pc).cloned() else { return };
        let options = show.offer(pc);
        let offer = options.offer;
        let command = Command::Share(ShareCommand::Show(options));
        let submitted = session.submit(&command);
        let (shared, audience, pc) = (Arc::clone(self), show.audience.clone(), *pc);
        self.runtime.spawn(async move {
            let result = session.finish(&shared, submitted).await;
            match &result {
                Ok(_) => {
                    let (link, can) = (session.link(), session.capabilities());
                    audience.take_seat((&pc, offer), session.id(), link, can);
                    if let Some(show) = lock(&shared.share).as_mut() {
                        shared.ask_for_class_view(show);
                    }
                    shared.catch_up();
                }
                // It is asked again when it's back.
                Err(RequestError::Offline) => {}
                Err(_) => {
                    audience.leave_seat(&pc, offer, Seat::Refused);
                }
            }
            shared.answered(&pc, &command, &result);
            shared.emit(ConsoleEvent::ShareChanged);
        });
    }

    /// Passes a picture on if it is for the class, and returns it if it isn't.
    pub(crate) fn pass_on(
        self: &Arc<Self>,
        pc: &PublicKey,
        packet: MediaPacket,
    ) -> Option<MediaPacket> {
        if packet.stream.0 < FIRST_SHARE {
            return Some(packet);
        }
        let is_behind = lock(&self.share)
            .as_mut()
            .filter(|show| show.stream == packet.stream && show.source.student() == Some(*pc))
            .is_some_and(|show| show.pass_on(packet));
        if is_behind {
            self.catch_up();
        }
        None
    }

    /// Asks the student whose screen is on show for a complete picture, until
    /// nobody is out of step any more. For this PC's own screen, its capturing
    /// thread sees to that.
    fn catch_up(self: &Arc<Self>) {
        let stream = {
            let mut share = lock(&self.share);
            let Some(show) = share.as_mut() else { return };
            let is_theirs = show.source.student().is_some();
            if !is_theirs || std::mem::replace(&mut show.relay.catching_up, true) {
                return;
            }
            show.stream
        };
        let shared = Arc::downgrade(self);
        self.runtime.spawn(async move {
            let mut pause = GATHER;
            loop {
                tokio::time::sleep(pause).await;
                let Some(shared) = shared.upgrade() else { return };
                let mut share = lock(&shared.share);
                let Some(show) = share.as_mut().filter(|show| show.stream == stream) else {
                    return;
                };
                let source = show.source.student().filter(|_| show.audience.is_behind());
                let Some(source) = source else {
                    show.relay.catching_up = false;
                    return;
                };
                shared.send(&source, &Command::Look(LookCommand::Refresh(stream)));
                pause = ASK_AGAIN;
            }
        });
    }

    pub(crate) fn heard_about_share(self: &Arc<Self>, pc: &PublicKey, event: ShareEvent) {
        let mut share = lock(&self.share);
        let Some(show) = share.as_mut() else { return };
        match event {
            ShareEvent::Closed(offer) => {
                if show.audience.leave_seat(pc, offer, Seat::Closed) {
                    show.control = show.control.filter(|holder| holder != pc);
                    self.emit(ConsoleEvent::ShareChanged);
                }
            }
            ShareEvent::Refresh => {
                show.audience.fell_behind(pc);
                drop(share);
                self.catch_up();
            }
            ShareEvent::Input(event) => {
                if show.control == Some(*pc) {
                    self.emit(ConsoleEvent::SharedInput { pc: *pc, event });
                }
            }
        }
    }

    /// A connection has ended. `was_current` says that no newer one took over.
    pub(crate) fn left_share(&self, pc: &PublicKey, connection: u64, was_current: bool) {
        let mut share = lock(&self.share);
        let Some(show) = share.as_mut() else { return };
        if was_current && show.source.student() == Some(*pc) {
            show.source_left();
        }
        if show.audience.leave(pc, connection) {
            show.control = show.control.filter(|holder| holder != pc);
            self.emit(ConsoleEvent::ShareChanged);
        }
    }

    /// Takes a shared screen off the PCs that aren't getting another one.
    fn end_share(self: &Arc<Self>, show: &Show, next: &[PublicKey]) {
        for (pc, seat) in show.audience.seats() {
            if seat != Seat::Closed && !next.contains(&pc) {
                self.send(&pc, &Command::Share(ShareCommand::Stop));
            }
        }
        show.audience.end();
        if let Some(pc) = show.source.student() {
            self.send(&pc, &Command::Look(LookCommand::CloseView(show.stream)));
        }
    }

    /// Submits a command now and deals with the answer in the background.
    pub(crate) fn send(self: &Arc<Self>, pc: &PublicKey, command: &Command) {
        let Some(session) = self.sessions().get(pc).cloned() else {
            return;
        };
        let submitted = session.submit(command);
        let (shared, pc, command) = (Arc::clone(self), *pc, command.clone());
        self.runtime.spawn(async move {
            let result = session.finish(&shared, submitted).await;
            shared.answered(&pc, &command, &result);
        });
    }

    fn answered(&self, pc: &PublicKey, command: &Command, result: &Result<Reply, RequestError>) {
        // Whatever has to last is asked for again once the PC is back.
        if let Err(RequestError::Offline) = result {
            return;
        }
        if let Command::Talk(TalkCommand::Withdraw(id)) = command
            && let Some(theirs) = lock(&self.letters).get_mut(pc)
        {
            theirs.withdrawn.retain(|other| other != id);
        }
        let Err(error) = result else { return };
        let action = command.audit_name();
        tracing::warn!(?pc, %error, action, "a request failed");
        // A teacher who looks can tell without a word that there is no picture.
        let is_seen = matches!(command, Command::Look(look) if !matches!(look, LookCommand::OpenView(view) if view.for_class));
        if !is_seen {
            self.emit(ConsoleEvent::Failed { pc: *pc, action, reason: error.to_string() });
        }
    }

    pub(crate) fn emit(&self, event: ConsoleEvent) {
        self.feed.hear(&event);
        let _ = self.events.send(event);
    }

    /// Changes the settings and saves them before returning.
    pub(crate) fn change<T>(
        &self,
        change: impl FnOnce(&mut ConsoleSettings) -> T,
    ) -> Result<T, StoreError> {
        let (result, own) = {
            let mut settings = self.settings();
            let result = change(&mut settings);
            (result, self.changes.fetch_add(1, Ordering::Relaxed) + 1)
        };
        // Writing takes a while on a busy disk, and a whole class may arrive at once.
        // Whoever waits here meanwhile usually finds their change in the next file.
        let mut saved = lock(&self.saved);
        if *saved < own {
            let (settings, latest) = {
                let settings = self.settings();
                (settings.clone(), self.changes.load(Ordering::Relaxed))
            };
            self.file.save(&settings)?;
            *saved = latest;
        }
        Ok(result)
    }

    /// Records a PC that proved it belongs here, or refreshes what we know.
    pub(crate) fn remember(
        &self,
        key: PublicKey,
        name: &str,
        address: Option<String>,
        cards: &[HardwareAddress],
    ) -> Result<(), StoreError> {
        let update = |pc: &mut KnownPc| {
            name.clone_into(&mut pc.name);
            pc.address = address.clone().or(pc.address.take());
            if !cards.is_empty() {
                pc.cards = cards.to_vec();
            }
        };
        let known = self.settings().pc(&key).cloned();
        if let Some(mut pc) = known.clone() {
            update(&mut pc);
            // Most PCs come back as they were.
            if known == Some(pc) {
                return Ok(());
            }
        }
        self.change(|settings| match settings.pc_mut(&key) {
            Some(pc) => update(pc),
            None => {
                settings.removed.retain(|removed| *removed != key);
                settings.pcs.push(KnownPc {
                    key,
                    name: name.to_owned(),
                    nickname: None,
                    address: address.clone(),
                    group: Vec::new(),
                    place: None,
                    cards: cards.to_vec(),
                    server: None,
                });
                // It has yet to hear what everybody notes.
                if settings.reports.notes.is_some() {
                    settings.reports.waiting.push(key);
                }
            }
        })?;
        self.emit(ConsoleEvent::PcChanged(key));
        Ok(())
    }

    pub(crate) fn next_call(&self) -> CallId {
        CallId(self.next_call.fetch_add(1, Ordering::Relaxed))
    }

    pub(crate) fn next_camera(&self) -> CameraId {
        CameraId(self.next_camera.fetch_add(1, Ordering::Relaxed))
    }

    /// Puts something into the log that a student did.
    pub(crate) fn note_student(&self, pc: &PublicKey, action: &str) {
        let (actor, target) = {
            let settings = self.settings();
            let name = settings.pc(pc).map(|pc| pc.name.clone()).unwrap_or_default();
            (settings.display_name.clone(), name)
        };
        self.note(actor, target, action);
    }

    /// Puts something into the log that no command did.
    pub(crate) fn note(&self, actor: String, target: String, action: &str) {
        let (action, detail) = (action.to_owned(), String::new());
        self.write_down(ActionRecord { actor, target, action, detail, outcome: Outcome::Done });
    }

    /// Puts something into the log, and tells other systems if they want to know.
    pub(crate) fn write_down(&self, record: ActionRecord) {
        self.write_down_at(Timestamp::now(), record);
    }

    /// The same for something that was done a moment ago.
    pub(crate) fn write_down_at(&self, at: Timestamp, record: ActionRecord) {
        self.feed.hear_action(at, &record);
        self.log.write(at, record);
    }

    /// To be held by whatever has to end before the console is closed.
    pub(crate) fn whole(&self) -> Arc<()> {
        Arc::clone(&self.whole)
    }

    pub(crate) fn is_closing(&self) -> bool {
        self.closing.load(Ordering::Relaxed)
    }

    /// Makes this the PC's connection, in place of any older one. It fails once
    /// the console is closing.
    pub(crate) fn register(&self, key: PublicKey, session: &Session) -> bool {
        let older = {
            let mut sessions = self.sessions();
            if self.is_closing() {
                return false;
            }
            sessions.insert(key, session.clone())
        };
        self.stop_waking(&key);
        if let Some(older) = older {
            older.close();
        }
        true
    }

    /// Makes sure one task is keeping this PC connected, if we know its address.
    pub(crate) fn keep_dialling(self: &Arc<Self>, key: PublicKey) {
        let reachable = self.settings().pc(&key).is_some_and(|pc| pc.address.is_some());
        let mut dialling = lock(&self.dialling);
        if self.is_closing() {
            return;
        }
        if reachable && !dialling.get(&key).is_some_and(|task| !task.is_finished()) {
            let task = tokio::spawn(dial_forever(Arc::clone(self), key));
            dialling.insert(key, task.abort_handle());
        }
    }

    /// Goes on waking a PC for a minute, unless it is back sooner.
    fn wake_again(self: &Arc<Self>, key: PublicKey, nearby: Vec<IpAddr>) {
        let shared = Arc::downgrade(self);
        let mut waking = lock(&self.waking);
        if self.is_closing() || self.sessions().contains_key(&key) {
            return;
        }
        let task = self.runtime.spawn(async move {
            for pause in wake::AGAIN {
                tokio::time::sleep(pause).await;
                let Some(shared) = shared.upgrade() else { return };
                let Some(pc) = shared.settings().pc(&key).cloned() else { return };
                let _ = wake::wake(&pc.cards, pc.address.as_deref(), &nearby).await;
            }
        });
        if let Some(before) = waking.insert(key, task.abort_handle()) {
            before.abort();
        }
    }

    /// Whoever switches the PC off again must not see it come back by itself.
    fn stop_waking(&self, key: &PublicKey) {
        if let Some(task) = lock(&self.waking).remove(key) {
            task.abort();
        }
    }

    /// Stops waiting longer and longer between calls to a PC that has been away,
    /// because it may be back soon.
    pub(crate) fn call_often_again(self: &Arc<Self>, key: PublicKey) {
        if self.sessions().contains_key(&key) {
            return;
        }
        self.stop_dialling(&key);
        self.keep_dialling(key);
    }

    pub(crate) fn stop_dialling(&self, key: &PublicKey) {
        if let Some(task) = lock(&self.dialling).remove(key) {
            task.abort();
        }
    }
}

/// The running teacher side. Dropping it disconnects every PC.
pub struct Console {
    shared: Arc<Shared>,
}

impl Console {
    pub async fn start(
        config: ConsoleConfig,
        identity: Identity,
        media: MediaHandler,
    ) -> Result<(Self, mpsc::UnboundedReceiver<ConsoleEvent>), ConsoleError> {
        let file = SettingsFile::new(config.folder.join("console.toml"));
        let settings: ConsoleSettings = file.load()?.value;
        let log = ActionWriter::open(config.folder.join("actions.redb"))?;
        let index = config.folder.join("recordings.redb");
        let recordings = Recordings::open(index, config.recordings, config.room, config.zone)?;
        let sending = SendingDesk::open(
            &config.folder.join("sent.redb"),
            recordings.index().clone(),
            settings.sending.clone(),
            config.asker,
        )?;
        let whole = Arc::<()>::default();
        let events_waiting = config.folder.join("events.redb");
        let feed = Feed::open(&events_waiting, settings.feed.clone(), Arc::clone(&whole))?;
        let usage = UsageDesk::open(&config.folder.join("history.redb"))?;
        let history = HistoryDesk::new(settings.history.clone());
        let stockroom = Stockroom::open(&config.folder.join("equipment.redb"))?;

        let wanted = config
            .listen
            .or(settings.listen_port.map(|port| SocketAddr::from(([0, 0, 0, 0], port))));
        // Servers will say who works on them.
        let known = settings.pcs.iter().filter(|pc| pc.server.is_none());
        let known: Vec<_> = known.map(|pc| pc.key).collect();
        let speed_limit = settings.files.speed_limit();
        let (events, inbox) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            identity,
            events,
            media,
            log,
            file,
            settings: Mutex::new(settings),
            changes: AtomicU64::default(),
            saved: Mutex::default(),
            sessions: Mutex::default(),
            walls: Mutex::default(),
            holds: Mutex::default(),
            letters: Mutex::default(),
            limits: Mutex::default(),
            in_place: Mutex::default(),
            share: Mutex::default(),
            next_share: AtomicU32::new(FIRST_SHARE),
            voice: Mutex::default(),
            cameras: Mutex::default(),
            next_camera: AtomicU32::new(1),
            next_call: AtomicU32::new(1),
            levels: Arc::default(),
            sound: config.sound,
            moves: Moves::new(speed_limit),
            recordings,
            sending,
            feed,
            usage,
            history,
            stockroom,
            dialling: Mutex::default(),
            waking: Mutex::default(),
            listening: Mutex::default(),
            closing: AtomicBool::new(false),
            runtime: Handle::current(),
            whole,
        });
        for key in known {
            shared.keep_dialling(key);
        }
        shared.keep_recording();
        if let Some(ended) = shared.ended_recordings() {
            shared.keep_sending(ended);
        }
        shared.keep_feed();
        shared.keep_usage();
        shared.keep_history();
        shared.keep_equipment();
        let console = Self { shared };
        if let Err(error) = console.handle().listen_on(wanted) {
            tracing::error!(%error, "PCs can't connect to this console");
            console.shared.emit(ConsoleEvent::NotListening { reason: error.to_string() });
        }
        Ok((console, inbox))
    }

    pub fn handle(&self) -> ConsoleHandle {
        ConsoleHandle { shared: Arc::clone(&self.shared) }
    }

    /// Disconnects every PC and waits until everything is written to disk. Drop
    /// every [`ConsoleHandle`] first.
    pub async fn stop(self) {
        let whole = Arc::downgrade(&self.shared.whole);
        drop(self);
        released(whole).await;
    }
}

/// Waits until every task has let go of the core and it has been taken apart. The
/// action log is then on disk and can be opened again.
async fn released(whole: Weak<()>) {
    let end = Instant::now() + CLOSE_LIMIT;
    while whole.strong_count() > 0 {
        if Instant::now() >= end {
            tracing::warn!("something is still running after closing");
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.shared.closing.store(true, Ordering::Relaxed);
        self.shared.note_who_is_here();
        // This also ends the thread that captures the screen.
        if let Some(show) = lock(&self.shared.share).take() {
            show.audience.end();
        }
        // And this one the threads that use the microphone and the loudspeakers.
        lock(&self.shared.voice).take();
        if let Some((_, task)) = lock(&self.shared.listening).take() {
            task.abort();
        }
        self.shared.moves.close();
        self.shared.recordings.close();
        self.shared.sending.close();
        self.shared.feed.close();
        for list in [&self.shared.dialling, &self.shared.waking] {
            for (_, task) in lock(list).drain() {
                task.abort();
            }
        }
        for (_, session) in self.shared.sessions().drain() {
            session.close();
        }
    }
}

/// Acts on PCs. Cheap to clone, and safe to use from the interface thread.
#[derive(Clone)]
pub struct ConsoleHandle {
    pub(crate) shared: Arc<Shared>,
}

impl ConsoleHandle {
    pub fn public_key(&self) -> PublicKey {
        self.shared.identity.public()
    }

    /// A copy of the current settings.
    pub fn settings(&self) -> ConsoleSettings {
        self.shared.settings().clone()
    }

    pub fn change_settings<T>(
        &self,
        change: impl FnOnce(&mut ConsoleSettings) -> T,
    ) -> Result<T, StoreError> {
        self.shared.change(change)
    }

    /// Where PCs can connect to us, if listening is on.
    pub fn listening(&self) -> Option<SocketAddr> {
        lock(&self.shared.listening).as_ref().map(|(address, _)| *address)
    }

    /// Starts or stops listening for PCs that connect to us. If the new address
    /// can't be opened, the old one stays in use.
    pub fn listen_on(&self, wanted: Option<SocketAddr>) -> Result<(), ConsoleError> {
        let mut listening = lock(&self.shared.listening);
        if listening.as_ref().map(|(address, _)| *address) == wanted {
            return Ok(());
        }
        let started = match wanted {
            None => None,
            Some(wanted) => {
                let failed = |source| ConsoleError::Listen { port: wanted.port(), source };
                let _runtime = self.shared.runtime.enter();
                let socket = std::net::TcpListener::bind(wanted).map_err(failed)?;
                socket.set_nonblocking(true).map_err(failed)?;
                let listener = TcpListener::from_std(socket).map_err(failed)?;
                let address = listener.local_addr().map_err(failed)?;
                let task = tokio::spawn(listen(Arc::clone(&self.shared), listener));
                Some((address, task.abort_handle()))
            }
        };
        if let Some((_, old)) = std::mem::replace(&mut *listening, started) {
            old.abort();
        }
        Ok(())
    }

    /// Drops every connection so that it is made again, which is how PCs learn
    /// that the teacher's name has changed.
    pub fn reconnect(&self) {
        for session in self.shared.sessions().values() {
            session.close();
        }
    }

    /// Notes something that was done to this console itself, such as a new password.
    pub fn note(&self, action: &str, target: &str, detail: &str) {
        let record = ActionRecord {
            actor: self.shared.settings().display_name.clone(),
            target: target.into(),
            action: action.into(),
            detail: detail.into(),
            outcome: Outcome::Done,
        };
        self.shared.write_down(record);
    }

    /// What this console did between two moments, newest first.
    pub fn actions(
        &self,
        from: Timestamp,
        to: Timestamp,
        limit: usize,
    ) -> Result<Vec<LoggedAction>, StoreError> {
        self.shared.log.between(from, to, limit)
    }

    pub fn is_online(&self, pc: &PublicKey) -> bool {
        self.shared.sessions().contains_key(pc)
    }

    /// Creates the file an administrator installs on student PCs. It works on any
    /// number of PCs until it expires.
    pub fn create_enrolment(
        &self,
        role: Role,
        valid_hours: u32,
        console_addresses: Vec<String>,
    ) -> Result<EnrolmentFile, ConsoleError> {
        let now = Timestamp::now();
        let expires =
            now.checked_add(i64::from(valid_hours).hours()).map_err(|_| ConsoleError::BadPeriod)?;
        let settings = self.settings();
        let key = self.public_key();
        let mut file =
            EnrolmentFile::new(settings.school, settings.display_name, key, role, expires)?;
        file.console_addresses = console_addresses;
        self.shared.change(|settings| {
            settings.enrolments.retain(|old| old.expires > now);
            settings.enrolments.push(Enrolment { role, token: file.token.clone(), expires });
        })?;
        Ok(file)
    }

    /// Connects to a PC at an address, which adds it if it is enrolled with us.
    /// The connection stays open after this returns.
    pub async fn add_by_address(&self, address: impl Into<String>) -> Result<(), AddError> {
        let (shared, address) = (Arc::clone(&self.shared), address.into());
        let (report, mut outcome) = mpsc::unbounded_channel();
        self.shared.runtime.spawn(async move {
            let joined = report.clone();
            let ended = dial(&shared, &address, None, move || {
                let _ = joined.send(Ok(()));
            })
            .await;
            // Only the first report counts, so this one matters only if the PC
            // never joined.
            let _ = report.send(Err(match ended {
                Ok(Ended::Served | Ended::Refused) => AddError::NotEnrolled,
                Ok(Ended::TimedOut) => AddError::Unreachable(LinkError::TimedOut),
                Ok(Ended::HungUp) => AddError::HungUp,
                Ok(Ended::NotSaved(error)) => AddError::NotSaved(error),
                Err(error) => AddError::Unreachable(error),
            }));
        });
        outcome.recv().await.unwrap_or(Err(AddError::NotEnrolled))
    }

    /// Removes a PC. It can only come back with a new enrolment. Whoever works on a server
    /// goes with it. Somebody who is removed alone comes back when they sign in again.
    pub fn forget(&self, pc: &PublicKey) -> Result<(), StoreError> {
        let is_own_pc = self.shared.settings().pc(pc).is_some_and(|pc| pc.server.is_none());
        let workplaces = self.shared.settings().workplaces_of(pc);
        for workplace in workplaces {
            self.forget(&workplace)?;
        }
        self.shared.stop_dialling(pc);
        self.shared.stop_waking(pc);
        if let Some(session) = self.shared.sessions().remove(pc) {
            session.close();
        }
        lock(&self.shared.walls).remove(pc);
        lock(&self.shared.holds).remove(pc);
        lock(&self.shared.letters).remove(pc);
        lock(&self.shared.limits).remove(pc);
        lock(&self.shared.in_place).remove(pc);
        lock(&self.shared.cameras).remove(pc);
        self.shared.moves.forget(pc);
        self.shared.recordings.forget(pc);
        self.shared.usage.forget(pc);
        self.shared.stockroom.forget(pc);
        if let Some(show) = &*lock(&self.shared.share) {
            show.audience.remove(pc);
        }
        if let Some(line) = &*lock(&self.shared.voice) {
            line.forget(pc);
        }
        self.shared.change(|settings| {
            settings.pcs.retain(|known| known.key != *pc);
            if is_own_pc {
                settings.removed.push(*pc);
            }
            settings.rules.waiting.retain(|waiting| waiting.pc != *pc);
            settings.reports.waiting.retain(|waiting| waiting != pc);
            settings.reports.to_forget.retain(|waiting| waiting != pc);
        })?;
        self.shared.emit(ConsoleEvent::PcChanged(*pc));
        Ok(())
    }

    /// Asks a PC to do something. The command is on its way when this returns, so
    /// commands arrive in the order of the calls. Its answer comes later.
    pub fn request(
        &self,
        pc: &PublicKey,
        command: Command,
    ) -> impl Future<Output = Result<Reply, RequestError>> + Send + use<> {
        let session = self.shared.sessions().get(pc).cloned();
        let submitted = session.map(|session| (session.submit(&command), session));
        let shared = Arc::clone(&self.shared);
        async move {
            let (submitted, session) = submitted.ok_or(RequestError::Offline)?;
            session.finish(&shared, submitted).await
        }
    }

    /// Sets the wall picture wanted from a PC, now and after any reconnection.
    pub fn set_wall(&self, pc: &PublicKey, options: Option<WallOptions>) {
        match options {
            Some(options) => lock(&self.shared.walls).insert(*pc, options),
            None => lock(&self.shared.walls).remove(pc),
        };
        self.shared.ask_for_wall(pc, true);
    }

    /// Locks a PC's input or covers its screens, now and after any reconnection.
    pub fn set_hold(&self, pc: &PublicKey, hold: Hold) {
        if hold.is_nothing() {
            lock(&self.shared.holds).remove(pc);
        } else {
            lock(&self.shared.holds).insert(*pc, hold);
        }
        self.shared.ask_for_hold(pc, true);
    }

    pub fn hold(&self, pc: &PublicKey) -> Hold {
        lock(&self.shared.holds).get(pc).cloned().unwrap_or_default()
    }

    /// Keeps a PC's sound at or below this many percent, now and after any
    /// reconnection. `None` lets go of it.
    pub fn set_loudest(&self, pc: &PublicKey, loudest: Option<u8>) {
        match loudest {
            Some(loudest) => lock(&self.shared.limits).insert(*pc, loudest),
            None => lock(&self.shared.limits).remove(pc),
        };
        self.shared.ask_for_limit(pc, true);
    }

    pub fn loudest(&self, pc: &PublicKey) -> Option<u8> {
        lock(&self.shared.limits).get(pc).copied()
    }

    /// Wakes PCs that are switched off or asleep. `nearby` are the broadcast
    /// addresses of the networks this PC is in. Returns the PCs that can't be woken,
    /// and why. For the others only time will tell: they connect when they are up.
    pub async fn wake(&self, pcs: &[PublicKey], nearby: &[IpAddr]) -> Vec<(PublicKey, String)> {
        let calls = pcs.iter().map(|key| {
            let (shared, key, nearby) = (Arc::clone(&self.shared), *key, nearby.to_vec());
            self.shared.runtime.spawn(async move {
                let pc = shared.settings().pc(&key).cloned();
                let (name, result) = match pc {
                    None => return (key, Ok(())),
                    Some(pc) if pc.cards.is_empty() => {
                        let reason = "it has to be connected once before it can be woken";
                        (pc.name, Err(reason.to_owned()))
                    }
                    Some(pc) => {
                        let sent = wake::wake(&pc.cards, pc.address.as_deref(), &nearby).await;
                        (pc.name, sent.map_err(|error| error.to_string()))
                    }
                };
                if result.is_ok() {
                    shared.call_often_again(key);
                    shared.wake_again(key, nearby);
                }
                let outcome = result.clone().map_or_else(Outcome::Refused, |()| Outcome::Done);
                let record = ActionRecord {
                    actor: shared.settings().display_name.clone(),
                    target: name,
                    action: "run.wake".into(),
                    detail: String::new(),
                    outcome,
                };
                shared.write_down(record);
                (key, result)
            })
        });
        let mut failed = Vec::new();
        for call in calls.collect::<Vec<_>>() {
            if let Ok((key, Err(reason))) = call.await {
                failed.push((key, reason));
            }
        }
        failed
    }

    /// Shows a message or question at a PC, like any request. One that stays open
    /// comes back after every reconnection, until it is withdrawn.
    pub fn send_letter(
        &self,
        pc: &PublicKey,
        letter: Letter,
    ) -> impl Future<Output = Result<(), RequestError>> + Send + use<> {
        let (id, pc) = (letter.id, *pc);
        if letter.stays_open() {
            lock(&self.shared.letters).entry(pc).or_default().staying.push(letter.clone());
        }
        let answer = self.request(&pc, Command::Talk(TalkCommand::Send(letter)));
        let console = self.clone();
        async move {
            let result = answer.await;
            match &result {
                Err(RequestError::Refused(_)) => {
                    if let Some(theirs) = lock(&console.shared.letters).get_mut(&pc) {
                        theirs.staying.retain(|letter| letter.id != id);
                    }
                }
                // It may have got there even so. Nobody would know to take it away.
                Err(_) => console.withdraw(&pc, id),
                Ok(_) => {}
            }
            result.map(drop)
        }
    }

    /// Takes a message or question away, at the latest when the PC is back.
    pub fn withdraw(&self, pc: &PublicKey, id: MessageId) {
        let mut letters = lock(&self.shared.letters);
        let theirs = letters.entry(*pc).or_default();
        theirs.staying.retain(|letter| letter.id != id);
        theirs.withdrawn.push(id);
        self.shared.send(pc, &Command::Talk(TalkCommand::Withdraw(id)));
        drop(letters);
    }

    /// Shows a screen to students, in place of any other. PCs that are away get it
    /// when they come back.
    pub fn share(&self, source: ShareSource, to: &[PublicKey], look: ShareLook) -> io::Result<()> {
        let stream = StreamId(self.shared.next_share.fetch_add(1, Ordering::Relaxed));
        let mut share = lock(&self.shared.share);
        if self.shared.is_closing() {
            return Ok(());
        }
        let mut show = Show::new(source, look, to.iter().copied(), stream);
        show.begin()?;
        if let Some(old) = share.take() {
            self.shared.end_share(&old, to);
        }
        self.shared.ask_for_class_view(&mut show);
        for pc in show.audience.seats().keys() {
            self.shared.show_to(pc, &show);
        }
        *share = Some(show);
        self.shared.emit(ConsoleEvent::ShareChanged);
        Ok(())
    }

    pub fn stop_sharing(&self) {
        if let Some(show) = lock(&self.shared.share).take() {
            self.shared.end_share(&show, &[]);
            self.shared.emit(ConsoleEvent::ShareChanged);
        }
    }

    pub fn sharing(&self) -> Option<Sharing> {
        lock(&self.shared.share).as_ref().map(|show| Sharing {
            source: show.source.clone(),
            look: show.look,
            seats: show.audience.seats(),
            control: show.control,
        })
    }

    /// Shows the screen to one more student, or again to one who has closed it.
    pub fn share_with(&self, pc: &PublicKey) {
        let share = lock(&self.shared.share);
        let Some(show) = share.as_ref().filter(|show| show.source.student() != Some(*pc)) else {
            return;
        };
        if show.audience.seat(pc) != Some(Seat::Watching) {
            show.audience.add(*pc);
            self.shared.show_to(pc, show);
            self.shared.emit(ConsoleEvent::ShareChanged);
        }
    }

    /// Lets one student use the teacher's screen, or nobody. What they do there
    /// arrives as [`ConsoleEvent::SharedInput`].
    pub fn share_control(&self, pc: Option<PublicKey>) {
        let mut share = lock(&self.shared.share);
        let Some(show) = share.as_mut().filter(|show| show.source.student().is_none()) else {
            return;
        };
        let pc = pc.filter(|pc| show.audience.seat(pc) == Some(Seat::Watching));
        let before = std::mem::replace(&mut show.control, pc);
        if before != pc {
            for changed in [before, pc].into_iter().flatten() {
                self.shared.show_to(&changed, show);
            }
            self.shared.emit(ConsoleEvent::ShareChanged);
        }
    }

    /// What a PC can do, while it is connected.
    pub fn capabilities(&self, pc: &PublicKey) -> Option<Capabilities> {
        self.shared.sessions().get(pc).map(Session::capabilities)
    }

    /// What this console may do on a PC, while it is connected.
    pub fn role(&self, pc: &PublicKey) -> Option<Role> {
        self.shared.sessions().get(pc).and_then(Session::role)
    }

    /// Passes on the teacher's mouse and keyboard. The PC ignores it unless it
    /// has given this console control.
    pub fn send_input(&self, pc: &PublicKey, event: InputEvent) {
        if let Some(session) = self.shared.sessions().get(pc) {
            session.input(event);
        }
    }

    /// Asks without waiting for the answer. Failures are logged.
    pub fn send(&self, pc: &PublicKey, command: &Command) {
        self.shared.send(pc, command);
    }
}

async fn listen(shared: Arc<Shared>, listener: TcpListener) {
    let places = Arc::new(Semaphore::new(UNPROVEN_LIMIT));
    let mut sessions = JoinSet::new();
    loop {
        while sessions.try_join_next().is_some() {}
        let Ok(place) = Arc::clone(&places).acquire_owned().await else {
            return;
        };
        match listener.accept().await {
            Ok((stream, _)) => {
                let shared = Arc::clone(&shared);
                sessions.spawn(async move {
                    let _ = stream.set_nodelay(true);
                    if let Ok(secured) = rw_link::accept(stream, &shared.identity).await {
                        session::serve(&shared, secured, None, move || drop(place)).await;
                    }
                });
            }
            Err(error) => {
                tracing::warn!(%error, "a connection could not be accepted");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

/// Opens one connection and serves it until it ends.
async fn dial(
    shared: &Arc<Shared>,
    address: &str,
    expected: Option<&PublicKey>,
    proven: impl FnOnce(),
) -> Result<Ended, LinkError> {
    let stream = timeout(DIAL_LIMIT, TcpStream::connect(address))
        .await
        .map_err(|_| LinkError::TimedOut)??;
    let _ = stream.set_nodelay(true);
    let secured = rw_link::connect(stream, &shared.identity, expected).await?;
    Ok(session::serve(shared, secured, Some(address.to_owned()), proven).await)
}

async fn dial_forever(shared: Arc<Shared>, key: PublicKey) {
    let mut backoff = Backoff::default();
    loop {
        let current = shared.sessions().get(&key).cloned();
        if let Some(session) = current {
            session.closed().await;
        }
        let Some(address) = shared.settings().pc(&key).and_then(|pc| pc.address.clone()) else {
            return;
        };
        match dial(&shared, &address, Some(&key), || {}).await {
            Ok(Ended::Served) => backoff.reset(),
            Ok(_) => {}
            Err(error) => tracing::debug!(%error, address, "PC not reachable"),
        }
        tokio::time::sleep(backoff.next_delay()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn everything_that_is_changed_at_the_same_time_is_in_the_file() {
        let folder = tempfile::TempDir::new().unwrap();
        let config = ConsoleConfig::new(folder.path().into());
        let identity = Identity::generate().unwrap();
        let (console, _events) =
            Console::start(config, identity, Arc::new(|_, _, _| ())).await.unwrap();
        let shared = &console.shared;
        let in_file = || {
            let file = SettingsFile::<ConsoleSettings>::new(folder.path().join("console.toml"));
            file.load().unwrap().value.pcs.len()
        };
        std::thread::scope(|scope| {
            for number in 1..=30 {
                scope.spawn(move || {
                    shared.remember(PublicKey([number; 32]), "LAB", None, &[]).unwrap();
                });
            }
        });
        assert_eq!((shared.settings().pcs.len(), in_file()), (30, 30));
        assert_eq!(*lock(&shared.saved), 30);
        // One that comes back as it was changes nothing.
        shared.remember(PublicKey([1; 32]), "LAB", None, &[]).unwrap();
        assert_eq!(shared.changes.load(Ordering::Relaxed), 30);
        shared.remember(PublicKey([1; 32]), "LAB-01", None, &[]).unwrap();
        assert_eq!(shared.changes.load(Ordering::Relaxed), 31);
    }

    #[tokio::test]
    async fn a_connection_that_finishes_late_cannot_reopen_a_closed_console() {
        let folder = tempfile::TempDir::new().unwrap();
        let config = ConsoleConfig::new(folder.path().into());
        let identity = Identity::generate().unwrap();
        let (console, _events) =
            Console::start(config, identity, Arc::new(|_, _, _| ())).await.unwrap();
        let shared = Arc::clone(&console.shared);
        let key = PublicKey([1; 32]);
        shared.remember(key, "LAB-01", Some("127.0.0.1:9".into()), &[]).unwrap();

        shared.keep_dialling(key);
        assert_eq!(lock(&shared.dialling).len(), 1);
        let first = lock(&shared.dialling)[&key].clone();
        shared.call_often_again(key);
        while !first.is_finished() {
            tokio::task::yield_now().await;
        }
        assert!(!lock(&shared.dialling)[&key].is_finished());
        drop(console);
        // This is what a session does right after it has announced its PC.
        shared.keep_dialling(key);
        assert!(lock(&shared.dialling).is_empty());
    }
}
