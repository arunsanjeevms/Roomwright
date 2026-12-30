//! Carries out commands in the signed-in user's session.
//!
//! Whatever a console keeps in place here, such as a locked keyboard, belongs to
//! its connection. When the connection ends for any reason, so does the lock.

use std::{collections::HashMap, fmt, sync::Arc, time::Duration};

use rw_media::{CaptureError, Grab, ScreenSource, jpeg};
use rw_proto::{
    CameraCommand, CameraEvent, CameraId, CameraOff, CameraOptions, Command, HelpCommand, Hold,
    HungUp, InputEvent, KeyStep, LONGEST_TEXT, Letter, LetterKind, LookCommand, MediaPacket,
    MessageId, MonitorChoice, PublicKey, Refusal, Reply, RunCommand, ScreenState, ShareCommand,
    ShareEvent, ShareOptions, Shell, StreamId, StudentEvent, StudentStatus, TalkCommand,
    TeacherHere, TerminalCommand, TerminalId, TerminalSize, VoiceCommand, VoiceEvent, VoicePacket,
};
use tokio::{
    sync::{Notify, mpsc, oneshot, watch},
    task::{JoinHandle, spawn_blocking},
    time::{MissedTickBehavior, interval},
};

use crate::{
    AskAgain, CameraHere, CameraStage, Cameras, CommandLine, Deed, Disk, EyesUp, InUse, Leaving,
    News, NotesShown, Received, RulesHere, Scene, SessionId, SharedScreen, SoundLimit, Sounds,
    StudentAction, TimeLeft, Viewer, VoiceHere, VoiceStage, Watching,
    camera::{Lens, LensStage},
    files::Files,
    guard::{Caught, Guard, Guarded},
    observer::Observer,
    streams::{self, Hub},
    tally::Glance,
    terminals::Terminal,
    voice::Line,
    warden::ToWarden,
};

const STATUS_INTERVAL: Duration = Duration::from_secs(2);
/// Idle time is reported in steps, so a quiet PC doesn't send a constant trickle
/// of updates that all say the same thing.
const IDLE_STEP: u32 = 30;
const SNAPSHOT_QUALITY: u8 = 90;
/// More open messages than this from one console are refused.
const MOST_LETTERS: usize = 20;
const LONGEST_CLIPBOARD: usize = 1024 * 1024;
const MOST_KEY_STEPS: usize = 200;
/// Command lines that one console may have open here.
const MOST_TERMINALS: usize = 4;

/// What the desk needs from Windows, or from a stand-in during tests. Every
/// error is a sentence for the teacher.
pub trait Platform: InUse + Sounds + Cameras {
    fn open_screen(&self) -> Result<Box<dyn ScreenSource>, CaptureError>;
    fn status(&self) -> StudentStatus;
    /// Draws what the student should see from now on.
    fn show(&self, scene: &Scene);
    /// The next packet of the shared screen that is part of the scene. It must not
    /// wait. `again` asks for a complete picture after missing one.
    fn show_shared(&self, packet: MediaPacket, again: &AskAgain);
    fn lock_input(&self, locked: bool) -> Result<(), String>;
    fn input(&self, event: InputEvent, monitor: MonitorChoice);
    fn press_keys(&self, steps: &[KeyStep]) -> Result<(), String>;
    fn clipboard(&self) -> Result<String, String>;
    fn set_clipboard(&self, text: &str) -> Result<(), String>;
    /// Does something once, with the rights of the student. It may take a while.
    fn run(&self, command: &RunCommand) -> Result<Reply, String>;
    /// Keeps the sound at or below this many percent. `None` lets go of it.
    fn limit_volume(&self, loudest: Option<u8>);
    /// Tells the student what has just been done here.
    fn tell(&self, news: &News);
    /// The student's files.
    fn disk(&self) -> Arc<dyn Disk>;
    /// Starts a program that reads commands, with the rights of the student.
    fn open_shell(&self, shell: Shell, size: TerminalSize) -> Result<Arc<dyn CommandLine>, String>;
}

/// The way to one console.
pub trait ConsolePort: Send + Sync + 'static {
    fn has_room(&self) -> bool;
    /// Returns whether the packet was accepted.
    fn send_media(&self, packet: MediaPacket) -> bool;
    /// Never waits. What finds no room is left out.
    fn send_voice(&self, packet: VoicePacket);
    fn send_event(&self, event: StudentEvent);
}

pub(crate) type Answering = oneshot::Sender<Result<Reply, Refusal>>;

pub(crate) enum Order {
    Attach {
        session: SessionId,
        viewer: Viewer,
        port: Arc<dyn ConsolePort>,
    },
    Detach(SessionId),
    Run {
        session: SessionId,
        command: Command,
        reply: Answering,
    },
    Input {
        session: SessionId,
        event: InputEvent,
    },
    Picture {
        session: SessionId,
        packet: MediaPacket,
    },
    Voice {
        session: SessionId,
        packet: VoicePacket,
    },
    Student(StudentAction),
    /// The shared screen can't be shown without a complete picture.
    RefreshShare,
    /// The caretaker has started a countdown, or called it off.
    Announce(Option<Leaving>),
    /// These rules apply from now on, or none do. The warden decides about whatever
    /// goes beyond them.
    Rules(Option<Box<RulesHere>>, mpsc::Sender<ToWarden>),
    Time(Option<TimeLeft>),
    /// This is noted from now on, or nothing. The notekeeper wants to know what is
    /// going on here.
    Notes(Option<NotesShown>, mpsc::Sender<Glance>),
    /// Something for the student to know.
    Tell(News),
    /// Answers once everything before it has been carried out.
    CatchUp(oneshot::Sender<()>),
    /// The guard has found something that the rules don't allow.
    Caught(Caught),
    /// This command line has come to its end, or never opened.
    TerminalEnded(SessionId, TerminalId),
    /// Whether this PC has a camera, for a console that wants to see its student.
    CameraFound {
        session: SessionId,
        camera: CameraId,
        found: bool,
        reply: Answering,
    },
    /// Why there are no pictures of the student although the camera is on, or `None`.
    CameraTrouble {
        session: SessionId,
        camera: CameraId,
        reason: Option<String>,
    },
}

/// Sends work to a [`Desk`].
#[derive(Clone)]
pub struct DeskHandle {
    pub(crate) orders: mpsc::Sender<Order>,
    pub(crate) status: watch::Receiver<StudentStatus>,
}

impl fmt::Debug for DeskHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeskHandle")
    }
}

impl DeskHandle {
    pub async fn attach(&self, session: SessionId, viewer: Viewer, port: Arc<dyn ConsolePort>) {
        let _ = self.orders.send(Order::Attach { session, viewer, port }).await;
    }

    pub async fn detach(&self, session: SessionId) {
        let _ = self.orders.send(Order::Detach(session)).await;
    }

    /// Hands a command to the desk, which carries commands out in this order.
    pub async fn start_command(
        &self,
        session: SessionId,
        command: Command,
    ) -> Result<Running, Refusal> {
        let (reply, answer) = oneshot::channel();
        let order = Order::Run { session, command, reply };
        self.orders.send(order).await.map_err(|_| closing())?;
        Ok(Running(answer))
    }

    /// Passes on a mouse or keyboard event. It counts only while this console
    /// has control.
    pub async fn input(&self, session: SessionId, event: InputEvent) {
        let _ = self.orders.send(Order::Input { session, event }).await;
    }

    /// Passes on a picture of a shared screen. It never waits: one that finds no
    /// room is dropped, and the next one shows that it is missing.
    pub fn picture(&self, session: SessionId, packet: MediaPacket) {
        if self.orders.try_send(Order::Picture { session, packet }).is_err() {
            tracing::debug!("skipped a shared picture because the desk is behind");
        }
    }

    /// Passes on a moment of the teacher's voice. It never waits, like `picture`.
    pub fn voice(&self, session: SessionId, packet: VoicePacket) {
        if self.orders.try_send(Order::Voice { session, packet }).is_err() {
            tracing::debug!("skipped a moment of a voice because the desk is behind");
        }
    }

    /// Something the student did. It can be called from any thread, and fails
    /// only when far too much is waiting already.
    pub fn student(&self, action: StudentAction) {
        if self.orders.try_send(Order::Student(action)).is_err() {
            tracing::warn!("an action by the student was lost");
        }
    }

    pub(crate) async fn announce(&self, leaving: Option<Leaving>) {
        let _ = self.orders.send(Order::Announce(leaving)).await;
    }

    pub(crate) async fn rules(&self, rules: Option<RulesHere>, warden: mpsc::Sender<ToWarden>) {
        let _ = self.orders.send(Order::Rules(rules.map(Box::new), warden)).await;
    }

    pub(crate) async fn time(&self, time: Option<TimeLeft>) {
        let _ = self.orders.send(Order::Time(time)).await;
    }

    pub(crate) async fn notes(&self, notes: Option<NotesShown>, keeper: mpsc::Sender<Glance>) {
        let _ = self.orders.send(Order::Notes(notes, keeper)).await;
    }

    pub(crate) async fn tell(&self, news: News) {
        let _ = self.orders.send(Order::Tell(news)).await;
    }

    /// Waits until the desk has carried out everything it was sent so far, or has
    /// passed it on to an agent.
    pub(crate) async fn catch_up(&self) {
        let (done, wait) = oneshot::channel();
        if self.orders.send(Order::CatchUp(done)).await.is_ok() {
            let _ = wait.await;
        }
    }

    pub fn status(&self) -> watch::Receiver<StudentStatus> {
        self.status.clone()
    }
}

/// A command the desk has taken on.
pub struct Running(pub(crate) oneshot::Receiver<Result<Reply, Refusal>>);

impl Running {
    pub async fn finish(self) -> Result<Reply, Refusal> {
        self.0.await.unwrap_or_else(|_| Err(closing()))
    }
}

fn closing() -> Refusal {
    Refusal::Failed("the student session is closing".into())
}

/// What a stream of this screen is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Wall,
    CloseUp,
    /// To be shown to other students.
    Class,
    Recording,
}

struct Stream {
    task: JoinHandle<()>,
    refresh: Arc<Notify>,
    monitor: MonitorChoice,
    interval: Duration,
    purpose: Purpose,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Attached {
    viewer: Viewer,
    port: Arc<dyn ConsolePort>,
    streams: HashMap<StreamId, Stream>,
    hold: Hold,
    share: Option<ShareOptions>,
    loudest: Option<u8>,
    terminals: HashMap<TerminalId, Terminal>,
    line: Option<Line>,
    lens: Option<Lens>,
}

impl Attached {
    fn locks_input(&self) -> bool {
        self.hold.lock_input || self.share.as_ref().is_some_and(|share| share.lock_input)
    }
}

/// A message or question from one console. It outlives the connection, so a short
/// dropout doesn't take a question away while someone is writing their answer.
struct Kept {
    owner: PublicKey,
    /// The connection it came over. A message stays open only as long as that
    /// lasts, and the console asks again after a dropout.
    session: SessionId,
    from: String,
    letter: Letter,
}

/// Owns everything that happens in one student's session.
pub struct Desk {
    platform: Arc<dyn Platform>,
    files: Files,
    attached: HashMap<SessionId, Attached>,
    hubs: HashMap<MonitorChoice, Hub>,
    /// Who has the mouse and keyboard, and for which monitor.
    control: Option<(SessionId, MonitorChoice)>,
    letters: Vec<Kept>,
    /// What a console that is away has yet to hear.
    unheard: Vec<(PublicKey, StudentEvent)>,
    hand_up: bool,
    leaving: Option<Leaving>,
    rules: Option<Box<RulesHere>>,
    time: Option<TimeLeft>,
    warden: Option<mpsc::Sender<ToWarden>>,
    /// Watches over programs and pages, while there are rules for them.
    guard: Option<Guard>,
    notes: Option<NotesShown>,
    /// Looks at what is going on here, while that is noted.
    observer: Option<Observer>,
    locked: bool,
    loudest: Option<u8>,
    shown: Scene,
    status: watch::Sender<StudentStatus>,
    again: AskAgain,
    /// The desk's own door, for what it starts. It is weak, so that the desk doesn't
    /// keep itself going.
    door: mpsc::WeakSender<Order>,
}

impl Desk {
    /// Starts the desk. It stops when every handle is gone.
    pub fn start(platform: Arc<dyn Platform>) -> DeskHandle {
        let (orders, inbox) = mpsc::channel(64);
        let (publish, status) = watch::channel(tidy(platform.status()));
        let desk = Self {
            files: Files::new(Arc::clone(&platform)),
            platform,
            attached: HashMap::new(),
            hubs: HashMap::new(),
            control: None,
            letters: Vec::new(),
            unheard: Vec::new(),
            hand_up: false,
            leaving: None,
            rules: None,
            time: None,
            warden: None,
            guard: None,
            notes: None,
            observer: None,
            locked: false,
            loudest: None,
            shown: Scene::default(),
            status: publish,
            again: AskAgain(orders.downgrade()),
            door: orders.downgrade(),
        };
        tokio::spawn(desk.work(inbox));
        DeskHandle { orders, status }
    }

    async fn work(mut self, mut inbox: mpsc::Receiver<Order>) {
        let mut poll = interval(STATUS_INTERVAL);
        poll.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                order = inbox.recv() => match order {
                    Some(order) => self.carry_out(order),
                    None => break,
                },
                _ = poll.tick() => self.publish_status(),
            }
        }
        self.attached.clear();
        self.letters.clear();
        self.leaving = None;
        (self.rules, self.time, self.guard) = (None, None, None);
        (self.notes, self.observer) = (None, None);
        let _ = self.settle();
    }

    fn carry_out(&mut self, order: Order) {
        match order {
            Order::Attach { session, viewer, port } => {
                if self.hand_up {
                    port.send_event(StudentEvent::HandRaised(true));
                }
                self.unheard.retain(|(owner, event)| {
                    let is_theirs = *owner == viewer.key;
                    if is_theirs {
                        port.send_event(event.clone());
                    }
                    !is_theirs
                });
                let console = Attached {
                    viewer,
                    port,
                    streams: HashMap::new(),
                    hold: Hold::default(),
                    share: None,
                    loudest: None,
                    terminals: HashMap::new(),
                    line: None,
                    lens: None,
                };
                self.attached.insert(session, console);
            }
            Order::Detach(session) => {
                self.attached.remove(&session);
                self.end_control(session);
                self.files.left(session);
            }
            Order::Run { session, command, reply } => {
                self.run(session, command, reply);
                return;
            }
            Order::Input { session, event } => {
                if let Some((holder, monitor)) = self.control
                    && holder == session
                {
                    self.platform.input(event, monitor);
                }
                return;
            }
            Order::Picture { session, packet } => {
                let share = self.attached.get(&session).and_then(|console| console.share.as_ref());
                if share.is_some_and(|share| share.stream == packet.stream) {
                    self.platform.show_shared(packet, &self.again);
                }
                return;
            }
            Order::Voice { session, packet } => {
                let line = self.attached.get(&session).and_then(|console| console.line.as_ref());
                if let Some(line) = line {
                    line.hear(&packet);
                }
                return;
            }
            Order::RefreshShare => {
                self.tell_sharer(|_| Some(ShareEvent::Refresh));
                return;
            }
            // Nothing else changes with this, and there are many of them.
            Order::Student(StudentAction::UseShared(event)) => {
                self.tell_sharer(|share| share.can_control.then_some(ShareEvent::Input(event)));
                return;
            }
            Order::Student(action) => self.student(action),
            Order::Announce(leaving) => self.leaving = leaving,
            Order::Rules(rules, warden) => {
                self.warden = Some(warden);
                self.keep_to(rules);
            }
            Order::Time(time) => self.time = time,
            Order::Notes(notes, keeper) => self.observe(notes, keeper),
            Order::CatchUp(done) => {
                let _ = done.send(());
                return;
            }
            Order::Tell(news) => {
                self.platform.tell(&news);
                return;
            }
            Order::Caught(caught) => {
                self.caught(caught);
                return;
            }
            Order::CameraFound { session, camera, found, reply } => {
                let result = self.camera_found(session, camera, found);
                let settled = self.settle().map_err(Refusal::Failed);
                let _ = reply.send(result.and_then(|done| settled.map(|()| done)));
                return;
            }
            Order::CameraTrouble { session, camera, reason } => {
                let Some(console) = self.attached.get_mut(&session) else { return };
                let lens = console.lens.as_mut().filter(|lens| lens.id() == camera);
                let Some(lens) = lens else { return };
                lens.trouble.clone_from(&reason);
                let event = CameraEvent::Trouble { camera, reason };
                console.port.send_event(StudentEvent::Camera(event));
            }
            Order::TerminalEnded(session, id) => {
                if let Some(console) = self.attached.get_mut(&session) {
                    console.terminals.remove(&id);
                }
            }
        }
        if let Err(problem) = self.settle() {
            tracing::warn!(problem, "the keyboard and mouse could not be switched");
        }
    }

    fn run(&mut self, session: SessionId, command: Command, reply: Answering) {
        let platform = Arc::clone(&self.platform);
        let result = match command {
            Command::Look(LookCommand::Snapshot(monitor)) => {
                aside(reply, move || take_snapshot(&*platform, monitor));
                return;
            }
            Command::Help(HelpCommand::PressKeys(steps)) => {
                aside(reply, move || {
                    if steps.len() > MOST_KEY_STEPS {
                        return Err(Refusal::Unsupported);
                    }
                    platform.press_keys(&steps).map(|()| Reply::Done).map_err(Refusal::Failed)
                });
                return;
            }
            Command::Help(HelpCommand::GetClipboard) => {
                aside(reply, move || {
                    let text = platform.clipboard().map_err(Refusal::Failed)?;
                    if text.len() > LONGEST_CLIPBOARD {
                        return Err(Refusal::Failed("the copied text is too long".into()));
                    }
                    Ok(Reply::Clipboard(text))
                });
                return;
            }
            // Not aside, because Ctrl+V may be right behind it.
            Command::Help(HelpCommand::SetClipboard(text)) if text.len() > LONGEST_CLIPBOARD => {
                Err(Refusal::Failed("the copied text is too long".into()))
            }
            Command::Help(HelpCommand::SetClipboard(text)) => {
                platform.set_clipboard(&text).map(|()| Reply::Done).map_err(Refusal::Failed)
            }
            Command::Look(look) => self.look(session, look),
            Command::Help(HelpCommand::TakeControl(monitor)) => self.take_control(session, monitor),
            Command::Help(HelpCommand::EndControl) => {
                self.end_control(session);
                Ok(Reply::Done)
            }
            Command::Help(HelpCommand::Hold(hold)) => self.hold(session, hold),
            Command::Talk(talk) => self.talk(session, talk),
            Command::Share(share) => self.share(session, share),
            Command::Voice(voice) => self.voice(session, voice),
            Command::Camera(CameraCommand::Ask(options)) => {
                self.look_for_camera(session, options, reply);
                let _ = self.settle();
                return;
            }
            Command::Camera(CameraCommand::End(camera)) => self.stop_camera(session, camera),
            Command::Run(run) if !run.is_valid() => Err(Refusal::Unsupported),
            Command::Run(RunCommand::LimitVolume(loudest)) => {
                self.attached(session).map(|console| {
                    console.loudest = loudest;
                    Reply::Done
                })
            }
            Command::Run(run) => {
                self.do_once(session, run, reply);
                return;
            }
            Command::Files(files) if !files.is_valid() => Err(Refusal::Unsupported),
            Command::Files(files) => match self.attached(session).map(|it| it.viewer.clone()) {
                Ok(viewer) => {
                    self.files.run(session, viewer, files, reply);
                    return;
                }
                Err(refusal) => Err(refusal),
            },
            Command::Terminal(terminal) if !terminal.is_valid() => Err(Refusal::Unsupported),
            Command::Terminal(TerminalCommand::Open { id, shell, size }) => {
                match self.open_terminal(session, (id, shell, size), reply) {
                    Ok(()) => {
                        let _ = self.settle();
                        return;
                    }
                    Err((refused, refusal)) => {
                        let _ = refused.send(Err(refusal));
                        return;
                    }
                }
            }
            Command::Terminal(terminal) => self.use_terminal(session, terminal),
            // The warden, the notekeeper, the stocktaker and the caretaker see to these.
            Command::Rules(_) | Command::Usage(_) | Command::Equipment(_) | Command::System => {
                Err(Refusal::Unsupported)
            }
        };
        // The answer says how it went, so what follows from the command comes first.
        let settled = self.settle().map_err(Refusal::Failed);
        let _ = reply.send(result.and_then(|done| settled.map(|()| done)));
    }

    /// Follows these rules from now on.
    fn keep_to(&mut self, rules: Option<Box<RulesHere>>) {
        let before = self.rules.take();
        let shown = |rules: &Option<Box<RulesHere>>| rules.as_ref().map(|it| it.shown.clone());
        if shown(&before) != shown(&rules) {
            let news = match (&rules, before) {
                (Some(rules), _) => {
                    Some((rules.shown.from.clone(), Deed::SetRules(rules.shown.name.clone())))
                }
                (None, Some(before)) => Some((before.shown.from, Deed::LiftedRules)),
                (None, None) => None,
            };
            if let Some((from, deed)) = news {
                self.platform.tell(&News { from, deed });
            }
        }
        self.rules = rules;
        let guarded = self
            .rules
            .as_ref()
            .map(|rules| Guarded { apps: rules.apps.clone(), sites: rules.sites.clone() });
        match (guarded.filter(|guarded| !guarded.is_nothing()), &self.guard) {
            (Some(guarded), Some(guard)) => guard.change(guarded),
            (Some(guarded), None) => self.guard = self.start_guard(guarded),
            (None, _) => self.guard = None,
        }
    }

    /// Has this much noted from now on.
    fn observe(&mut self, notes: Option<NotesShown>, keeper: mpsc::Sender<Glance>) {
        let what = |notes: &Option<NotesShown>| notes.as_ref().map(|notes| notes.settings);
        if what(&self.notes) != what(&notes) {
            let from = notes.as_ref().or(self.notes.as_ref()).map(|notes| notes.from.clone());
            let deed = what(&notes).map_or(Deed::KeepsNoNotes, Deed::KeepsNotes);
            self.platform.tell(&News { from: from.unwrap_or_default(), deed });
        }
        self.notes = notes;
        let wanted = what(&self.notes).filter(|what| what.needs_a_look());
        match (wanted, &self.observer) {
            (Some(what), Some(observer)) => observer.change(what),
            (Some(what), None) => {
                // One that finds no room is missed, but the next one follows soon.
                let tell = move |glance| drop(keeper.try_send(glance));
                let observer = Observer::start(self.platform.clone(), what, tell);
                self.observer = observer
                    .inspect_err(|error| tracing::error!(%error, "nothing can be noted"))
                    .ok();
            }
            (None, _) => self.observer = None,
        }
    }

    fn start_guard(&self, rules: Guarded) -> Option<Guard> {
        let (in_use, door): (Arc<dyn InUse>, _) = (self.platform.clone(), self.door.clone());
        let catch = move |caught| {
            if let Some(door) = door.upgrade() {
                let _ = door.blocking_send(Order::Caught(caught));
            }
        };
        match Guard::start(in_use, rules, catch) {
            Ok(guard) => Some(guard),
            Err(error) => {
                self.tell_warden(ToWarden::Problem(error.to_string()));
                None
            }
        }
    }

    fn caught(&self, caught: Caught) {
        // Late news about rules that are gone would only confuse.
        let Some(rules) = &self.rules else { return };
        match caught {
            Caught::Stopped { deed, tried } => {
                self.platform.tell(&News { from: rules.shown.from.clone(), deed });
                if let Some(tried) = tried {
                    for console in self.attached.values() {
                        console.port.send_event(StudentEvent::Blocked(tried.clone()));
                    }
                }
            }
            Caught::Problem(problem) => self.tell_warden(ToWarden::Problem(problem)),
        }
    }

    fn tell_warden(&self, message: ToWarden) {
        let sent = self.warden.as_ref().map(|warden| warden.try_send(message));
        if !matches!(sent, Some(Ok(()))) {
            tracing::warn!("nobody could be told about the rules");
        }
    }

    /// Does something and tells the student who did it.
    fn do_once(&self, session: SessionId, command: RunCommand, reply: Answering) {
        // The caretaker may be acting for a console that has gone in the meantime.
        let from = self.attached.get(&session).map(|console| console.viewer.name.clone());
        let platform = Arc::clone(&self.platform);
        aside(reply, move || {
            let done = platform.run(&command).map_err(Refusal::Failed)?;
            if let Some((from, deed)) = from.zip(Deed::of(&command, &done)) {
                platform.tell(&News { from, deed });
            }
            Ok(done)
        });
    }

    /// Answers as soon as it is open.
    fn open_terminal(
        &mut self,
        session: SessionId,
        what: (TerminalId, Shell, TerminalSize),
        reply: Answering,
    ) -> Result<(), (Answering, Refusal)> {
        let (platform, door, id) = (Arc::clone(&self.platform), self.door.clone(), what.0);
        let console = match self.attached(session) {
            Ok(console) => console,
            Err(refusal) => return Err((reply, refusal)),
        };
        if console.terminals.contains_key(&id) || console.terminals.len() >= MOST_TERMINALS {
            let reason = "too many command lines are open on this PC";
            return Err((reply, Refusal::Failed(reason.into())));
        }
        let port = Arc::clone(&console.port);
        let news = News { from: console.viewer.name.clone(), deed: Deed::OpenedCommandLine };
        let ended = move || {
            if let Some(door) = door.upgrade() {
                let _ = door.blocking_send(Order::TerminalEnded(session, id));
            }
        };
        console.terminals.insert(id, Terminal::open(platform, port, what, news, reply, ended));
        Ok(())
    }

    /// One that has just ended by itself is no reason to complain.
    fn use_terminal(
        &mut self,
        session: SessionId,
        command: TerminalCommand,
    ) -> Result<Reply, Refusal> {
        let terminals = &mut self.attached(session)?.terminals;
        match command {
            TerminalCommand::Open { .. } => return Err(Refusal::Unsupported),
            TerminalCommand::Type { id, keys } => {
                if let Some(terminal) = terminals.get(&id) {
                    terminal.type_in(keys);
                }
            }
            TerminalCommand::Resize { id, size } => {
                if let Some(terminal) = terminals.get(&id) {
                    terminal.resize(size);
                }
            }
            TerminalCommand::Seen { id, pieces } => {
                if let Some(terminal) = terminals.get(&id) {
                    terminal.seen(pieces);
                }
            }
            TerminalCommand::Close(id) => {
                terminals.remove(&id);
            }
        }
        Ok(Reply::Done)
    }

    fn take_control(
        &mut self,
        session: SessionId,
        monitor: MonitorChoice,
    ) -> Result<Reply, Refusal> {
        let key = self.attached(session)?.viewer.key;
        if let Some((holder, _)) = self.control
            && holder != session
            && let Some(other) = self.attached.get(&holder)
            && other.viewer.key != key
        {
            let name = &other.viewer.name;
            return Err(Refusal::Failed(format!("{name} is controlling this PC")));
        }
        self.control = Some((session, monitor));
        Ok(Reply::Done)
    }

    fn end_control(&mut self, session: SessionId) {
        if self.control.is_some_and(|(holder, _)| holder == session) {
            let monitor = self.control.take().map(|(_, monitor)| monitor).unwrap_or_default();
            self.platform.input(InputEvent::ReleaseAll, monitor);
        }
    }

    fn hold(&mut self, session: SessionId, hold: Hold) -> Result<Reply, Refusal> {
        if hold.eyes_up.as_ref().is_some_and(|text| text.len() > LONGEST_TEXT) {
            return Err(Refusal::Unsupported);
        }
        self.attached(session)?.hold = hold;
        Ok(Reply::Done)
    }

    fn share(&mut self, session: SessionId, command: ShareCommand) -> Result<Reply, Refusal> {
        let key = self.attached(session)?.viewer.key;
        let share = match command {
            ShareCommand::Show(options) => Some(options),
            ShareCommand::Stop => None,
        };
        if share.is_some() {
            for (_, other) in self.attached.iter_mut().filter(|(id, _)| **id != session) {
                // An older connection of the same console may not have ended yet.
                if other.viewer.key == key {
                    other.share = None;
                } else if other.share.is_some() {
                    let name = &other.viewer.name;
                    let reason = format!("{name} is already showing a screen on this PC");
                    return Err(Refusal::Failed(reason));
                }
            }
        }
        let stream = |share: &Option<ShareOptions>| share.as_ref().map(|share| share.stream);
        let console = self.attached(session)?;
        let is_new = share.is_some() && stream(&share) != stream(&console.share);
        console.share = share;
        if is_new {
            // After users have switched, the console doesn't know that this desk has
            // seen nothing yet. If nothing moves there, no gap would ever show it.
            console.port.send_event(StudentEvent::Share(ShareEvent::Refresh));
        }
        Ok(Reply::Done)
    }

    /// Whose screen is on show here. There is never more than one.
    fn sharer(&self) -> Option<(SessionId, &Attached, &ShareOptions)> {
        self.attached
            .iter()
            .find_map(|(session, console)| Some((*session, console, console.share.as_ref()?)))
    }

    fn tell_sharer(&self, event: impl Fn(&ShareOptions) -> Option<ShareEvent>) {
        if let Some((_, console, share)) = self.sharer()
            && let Some(event) = event(share)
        {
            console.port.send_event(StudentEvent::Share(event));
        }
    }

    fn voice(&mut self, session: SessionId, command: VoiceCommand) -> Result<Reply, Refusal> {
        let failed = |error: std::io::Error| Refusal::Failed(error.to_string());
        match command {
            VoiceCommand::Speak(call) => {
                self.clear_line(session)?;
                let platform = Arc::clone(&self.platform);
                let console = self.attached(session)?;
                console.line = Some(Line::speech(call, &platform, &console.port).map_err(failed)?);
            }
            VoiceCommand::Call(call) => {
                self.clear_line(session)?;
                self.can_agree()?;
                self.attached(session)?.line = Some(Line::ringing(call));
            }
            VoiceCommand::Record { call, on } => {
                let line = self.attached(session)?.line.as_mut();
                let line = line.filter(|it| it.call == call && it.stage == VoiceStage::Talking);
                let line = line.ok_or_else(|| Refusal::Failed("nobody is talking there".into()))?;
                line.is_recorded = on;
            }
            VoiceCommand::End(call) => {
                let console = self.attached(session)?;
                if let Some(line) = console.line.take_if(|line| line.call == call)
                    && line.stage == VoiceStage::Ringing
                {
                    let from = console.viewer.name.clone();
                    self.platform.tell(&News { from, deed: Deed::WantedToTalk });
                }
            }
        }
        Ok(Reply::Done)
    }

    /// Whether the student could say yes, and nobody else in their place.
    fn can_agree(&self) -> Result<(), Refusal> {
        if self.locked {
            let reason = "the keyboard and mouse are locked there, so nobody could accept";
            return Err(Refusal::Failed(reason.into()));
        }
        if self.control.is_some() {
            let reason = "a teacher is using the mouse and keyboard there, so the student \
                          couldn't accept by themselves";
            return Err(Refusal::Failed(reason.into()));
        }
        Ok(())
    }

    /// Makes sure that nobody else speaks here. Two voices at once would help no one.
    fn clear_line(&mut self, session: SessionId) -> Result<(), Refusal> {
        let key = self.attached(session)?.viewer.key;
        for other in self.attached.values_mut().filter(|console| console.line.is_some()) {
            if other.viewer.key != key {
                let name = &other.viewer.name;
                return Err(Refusal::Failed(format!("{name} is speaking on this PC")));
            }
            // An older connection of the same console may not have ended yet.
            other.line = None;
        }
        Ok(())
    }

    fn take_call(&mut self) {
        let platform = Arc::clone(&self.platform);
        for console in self.attached.values_mut() {
            let line = console.line.as_mut().filter(|line| line.stage == VoiceStage::Ringing);
            let Some(line) = line else { continue };
            let call = line.call;
            let event = match line.accept(&platform, &console.port) {
                Ok(()) => VoiceEvent::Accepted(call),
                Err(error) => {
                    tracing::error!(%error, "a call could not be taken");
                    console.line = None;
                    VoiceEvent::Ended { call, why: HungUp::Broken(error.to_string()) }
                }
            };
            console.port.send_event(StudentEvent::Voice(event));
        }
    }

    fn end_call(&mut self, why: &HungUp) {
        for console in self.attached.values_mut() {
            // The teacher's speech to the class isn't a call, so it can't be hung up.
            if let Some(line) = console.line.take_if(|line| line.stage != VoiceStage::Speech) {
                let event = VoiceEvent::Ended { call: line.call, why: why.clone() };
                console.port.send_event(StudentEvent::Voice(event));
            }
        }
    }

    /// Finds out whether there is a camera, before anybody is asked to switch it on.
    fn look_for_camera(&mut self, session: SessionId, options: CameraOptions, reply: Answering) {
        if let Err(refusal) = self.clear_lens(session).and_then(|()| self.can_agree()) {
            let _ = reply.send(Err(refusal));
            return;
        }
        if let Ok(console) = self.attached(session) {
            console.lens = Some(Lens::new(options));
        }
        let (platform, door, camera) = (Arc::clone(&self.platform), self.door.clone(), options.id);
        tokio::spawn(async move {
            let found = spawn_blocking(move || platform.has_camera()).await.unwrap_or(false);
            if let Some(door) = door.upgrade() {
                let _ = door.send(Order::CameraFound { session, camera, found, reply }).await;
            }
        });
    }

    /// Only one teacher at a time sees the student, so that it's clear who does.
    fn clear_lens(&mut self, session: SessionId) -> Result<(), Refusal> {
        let viewer = &self.attached(session)?.viewer;
        if !viewer.may_ask_for_camera {
            let reason = "cameras weren't allowed when this PC was added";
            return Err(Refusal::Failed(reason.into()));
        }
        let key = viewer.key;
        for other in self.attached.values_mut().filter(|console| console.lens.is_some()) {
            if other.viewer.key != key {
                let name = &other.viewer.name;
                return Err(Refusal::Failed(format!("{name} has asked for this camera already")));
            }
            other.lens = None;
        }
        Ok(())
    }

    fn camera_found(
        &mut self,
        session: SessionId,
        camera: CameraId,
        found: bool,
    ) -> Result<Reply, Refusal> {
        let lens = &mut self.attached(session)?.lens;
        if !found {
            lens.take_if(|lens| lens.id() == camera);
            return Err(Refusal::Failed("this PC has no camera".into()));
        }
        // The teacher may have changed their mind in the meantime.
        if let Some(lens) = lens.as_mut().filter(|lens| lens.id() == camera) {
            lens.stage = LensStage::Asked;
        }
        Ok(Reply::Done)
    }

    fn stop_camera(&mut self, session: SessionId, camera: CameraId) -> Result<Reply, Refusal> {
        let console = self.attached(session)?;
        if let Some(lens) = console.lens.take_if(|lens| lens.id() == camera)
            && lens.stage == LensStage::Asked
        {
            let from = console.viewer.name.clone();
            self.platform.tell(&News { from, deed: Deed::WantedToSee });
        }
        Ok(Reply::Done)
    }

    fn switch_camera_on(&mut self) {
        let platform = Arc::clone(&self.platform);
        for (session, console) in &mut self.attached {
            let lens = console.lens.as_mut().filter(|lens| lens.stage == LensStage::Asked);
            let Some(lens) = lens else { continue };
            let camera = lens.id();
            let event = match lens.switch_on(*session, &platform, &console.port, self.door.clone())
            {
                Ok(()) => CameraEvent::On(camera),
                Err(error) => {
                    tracing::error!(%error, "the camera could not be switched on");
                    console.lens = None;
                    CameraEvent::Ended { camera, why: CameraOff::Broken(error.to_string()) }
                }
            };
            console.port.send_event(StudentEvent::Camera(event));
        }
    }

    fn end_camera(&mut self, why: &CameraOff) {
        for console in self.attached.values_mut() {
            // While the PC is still looking for one, the student doesn't know about it.
            if let Some(lens) = console.lens.take_if(|lens| lens.stage != LensStage::Looking) {
                let event = CameraEvent::Ended { camera: lens.id(), why: why.clone() };
                console.port.send_event(StudentEvent::Camera(event));
            }
        }
    }

    fn talk(&mut self, session: SessionId, command: TalkCommand) -> Result<Reply, Refusal> {
        let viewer = &self.attached(session)?.viewer;
        let (owner, from) = (viewer.key, viewer.name.clone());
        let is_it = |kept: &Kept, id: MessageId| kept.owner == owner && kept.letter.id == id;
        match command {
            TalkCommand::Send(letter) => {
                if !letter.is_valid() {
                    return Err(Refusal::Unsupported);
                }
                let id = letter.id;
                let kept = Kept { owner, session, from, letter };
                if let Some(old) = self.letters.iter_mut().find(|kept| is_it(kept, id)) {
                    *old = kept;
                } else if self.letters.iter().filter(|kept| kept.owner == owner).count()
                    < MOST_LETTERS
                {
                    self.letters.push(kept);
                } else {
                    let reason = "too many messages are still open on this PC";
                    return Err(Refusal::Failed(reason.into()));
                }
            }
            TalkCommand::Withdraw(id) => self.letters.retain(|kept| !is_it(kept, id)),
            TalkCommand::LowerHand => self.raise_hand(false),
        }
        Ok(Reply::Done)
    }

    fn student(&mut self, action: StudentAction) {
        match action {
            StudentAction::RaiseHand(raised) => self.raise_hand(raised),
            StudentAction::Close(id) => self.finish_letter(id, StudentEvent::Closed(id), |kept| {
                matches!(kept.letter.kind, LetterKind::Message { .. })
            }),
            StudentAction::Answer { id, answer } => {
                let event = StudentEvent::Answered { id, answer: answer.clone() };
                self.finish_letter(id, event, |kept| kept.letter.accepts(&answer));
            }
            StudentAction::CloseShared => {
                let sharer = self.sharer().filter(|(_, _, share)| share.can_close);
                if let Some(session) = sharer.map(|(session, _, _)| session)
                    && let Some(console) = self.attached.get_mut(&session)
                    && let Some(share) = console.share.take()
                {
                    let event = ShareEvent::Closed(share.offer);
                    console.port.send_event(StudentEvent::Share(event));
                }
            }
            StudentAction::UseShared(_) => {}
            StudentAction::TakeCall => self.take_call(),
            StudentAction::EndCall => self.end_call(&HungUp::ByStudent),
            StudentAction::CameraOn => self.switch_camera_on(),
            StudentAction::CameraOff => self.end_camera(&CameraOff::ByStudent),
            StudentAction::MoreTime { password, minutes } => {
                if self.time.as_ref().is_some_and(|time| time.can_extend) {
                    self.tell_warden(ToWarden::MoreTime { password, minutes });
                }
            }
        }
    }

    fn raise_hand(&mut self, raised: bool) {
        if std::mem::replace(&mut self.hand_up, raised) != raised {
            for console in self.attached.values() {
                console.port.send_event(StudentEvent::HandRaised(raised));
            }
        }
    }

    /// Takes a letter away and tells whoever sent it.
    fn finish_letter(&mut self, id: MessageId, event: StudentEvent, fits: impl Fn(&Kept) -> bool) {
        let position = self.letters.iter().position(|kept| kept.letter.id == id);
        let Some(position) = position else { return };
        if !self.can_close(&self.letters[position]) || !fits(&self.letters[position]) {
            return;
        }
        let owner = self.letters.remove(position).owner;
        let mut heard = false;
        for console in self.attached.values().filter(|console| console.viewer.key == owner) {
            console.port.send_event(event.clone());
            heard = true;
        }
        if !heard && self.unheard.len() < MOST_LETTERS * 4 {
            self.unheard.push((owner, event));
        }
    }

    /// A message can't keep itself open once its teacher has gone.
    fn can_close(&self, kept: &Kept) -> bool {
        !kept.letter.stays_open() || !self.attached.contains_key(&kept.session)
    }

    fn look(&mut self, session: SessionId, command: LookCommand) -> Result<Reply, Refusal> {
        match command {
            LookCommand::WatchWall(options) => {
                let interval = Duration::from_millis(u64::from(options.interval_ms));
                let wanted = (options.stream, options.monitor, interval, Purpose::Wall);
                self.open(session, wanted, |s, p, r| tokio::spawn(streams::wall(options, s, p, r)))
            }
            LookCommand::OpenView(options) => {
                let interval = Duration::from_secs(1) / u32::from(options.max_fps.max(1));
                let purpose = if options.for_class { Purpose::Class } else { Purpose::CloseUp };
                let wanted = (options.stream, options.monitor, interval, purpose);
                self.open(session, wanted, |s, p, r| tokio::spawn(streams::view(options, s, p, r)))
            }
            LookCommand::Record(options) => {
                let interval = Duration::from_millis(u64::from(options.interval_ms));
                let wanted = (options.stream, options.monitor, interval, Purpose::Recording);
                self.close(session, |stream| stream.purpose == Purpose::Recording)?;
                let record = |s, p, r| tokio::spawn(streams::record(options, s, p, r));
                self.open(session, wanted, record)
            }
            LookCommand::StopWall => self.close(session, |stream| stream.purpose == Purpose::Wall),
            LookCommand::StopRecording => {
                self.close(session, |stream| stream.purpose == Purpose::Recording)
            }
            LookCommand::CloseView(id) => {
                self.attached(session)?.streams.remove(&id);
                Ok(Reply::Done)
            }
            LookCommand::Refresh(id) => {
                if let Some(stream) = self.attached(session)?.streams.get(&id) {
                    stream.refresh.notify_one();
                }
                Ok(Reply::Done)
            }
            LookCommand::Snapshot(_) => Err(Refusal::Unsupported),
        }
    }

    /// Starts a stream, replacing any with the same ID.
    fn open(
        &mut self,
        session: SessionId,
        (id, monitor, interval, purpose): (StreamId, MonitorChoice, Duration, Purpose),
        spawn: impl FnOnce(
            watch::Receiver<streams::Shot>,
            Arc<dyn ConsolePort>,
            Arc<Notify>,
        ) -> JoinHandle<()>,
    ) -> Result<Reply, Refusal> {
        let port = Arc::clone(&self.attached(session)?.port);
        let hub = self
            .hubs
            .entry(monitor)
            .or_insert_with(|| Hub::start(Arc::clone(&self.platform), monitor));
        let refresh = Arc::new(Notify::new());
        let task = spawn(hub.shots(), port, Arc::clone(&refresh));
        let stream = Stream { task, refresh, monitor, interval, purpose };
        self.attached(session)?.streams.insert(id, stream);
        Ok(Reply::Done)
    }

    fn close(
        &mut self,
        session: SessionId,
        matches: impl Fn(&Stream) -> bool,
    ) -> Result<Reply, Refusal> {
        self.attached(session)?.streams.retain(|_, stream| !matches(stream));
        Ok(Reply::Done)
    }

    fn attached(&mut self, session: SessionId) -> Result<&mut Attached, Refusal> {
        self.attached
            .get_mut(&session)
            .ok_or_else(|| Refusal::Failed("this console is no longer connected".into()))
    }

    /// Brings capture, the keyboard lock and everything the student sees in line
    /// with what the consoles want now.
    fn settle(&mut self) -> Result<(), String> {
        let streams = || self.attached.values().flat_map(|a| a.streams.values());
        self.hubs.retain(|monitor, hub| {
            let fastest = streams().filter(|s| s.monitor == *monitor).map(|s| s.interval).min();
            if let Some(interval) = fastest {
                hub.set_interval(interval);
            }
            fastest.is_some()
        });

        let mut scene = self.scene();
        let locked = scene.locked_by.is_some();
        // Whether somebody is listened to is up to them alone.
        let is_free = match scene.voice.as_ref().map(|voice| voice.stage) {
            Some(VoiceStage::Ringing) => !locked && self.control.is_none(),
            Some(VoiceStage::Talking) => !locked,
            Some(VoiceStage::Speech) | None => true,
        };
        if !is_free {
            self.end_call(&HungUp::NotFree);
            scene = self.scene();
        }
        // So is whether somebody is seen.
        let is_free = match scene.camera.as_ref().map(|camera| camera.stage) {
            Some(CameraStage::Asked) => !locked && self.control.is_none(),
            Some(CameraStage::On) => !locked,
            None => true,
        };
        if !is_free {
            self.end_camera(&CameraOff::NotFree);
            scene = self.scene();
        }
        // Someone who can't type should always see why, and never the reverse.
        if locked && scene != self.shown {
            self.platform.show(&scene);
        }
        let mut result = Ok(());
        if locked != self.locked {
            result = self.platform.lock_input(locked);
            if result.is_ok() || !locked {
                self.locked = locked;
            }
        }
        if !locked && scene != self.shown {
            self.platform.show(&scene);
        }
        let loudest = scene.sound.as_ref().map(|limit| limit.loudest);
        if loudest != self.loudest {
            self.platform.limit_volume(loudest);
            self.loudest = loudest;
        }
        self.shown = scene;
        self.publish_status();
        result
    }

    fn scene(&self) -> Scene {
        // Sorted, so that nothing changes just because a hash map was reordered.
        let mut consoles: Vec<(&SessionId, &Attached)> = self.attached.iter().collect();
        consoles.sort_by_key(|(session, _)| session.0);
        let names = |matches: &dyn Fn(&Attached) -> bool| {
            let matching = consoles.iter().filter(|(_, console)| matches(console));
            let mut names: Vec<String> =
                matching.map(|(_, console)| console.viewer.name.clone()).collect();
            names.sort();
            names.dedup();
            names
        };
        let used_for = |purpose| {
            names(&move |console: &Attached| {
                console.streams.values().any(|stream| stream.purpose == purpose)
            })
        };
        let watching = Watching {
            connected: names(&|_| true),
            on_wall: used_for(Purpose::Wall),
            close_up: used_for(Purpose::CloseUp),
            for_class: used_for(Purpose::Class),
            control: self.control.and_then(|(holder, _)| {
                self.attached.get(&holder).map(|console| console.viewer.name.clone())
            }),
            command_line: names(&|console| !console.terminals.is_empty()),
            recording: used_for(Purpose::Recording),
        };
        let locking_letter = self
            .letters
            .iter()
            .find(|kept| kept.letter.locks_input() && self.attached.contains_key(&kept.session));
        let locking_console = consoles.iter().find(|(_, console)| console.locks_input());
        let limits = consoles.iter().filter_map(|(_, console)| {
            let from = console.viewer.name.clone();
            console.loudest.map(|loudest| SoundLimit { from, loudest })
        });
        let by_the_rules = self.rules.as_ref().and_then(|rules| {
            let from = rules.shown.from.clone();
            rules.loudest.map(|loudest| SoundLimit { from, loudest })
        });
        Scene {
            leaving: self.leaving.clone(),
            watching,
            locked_by: locking_console
                .map(|(_, console)| console.viewer.name.clone())
                .or(locking_letter.map(|kept| kept.from.clone())),
            eyes_up: consoles.iter().find_map(|(_, console)| {
                let text = console.hold.eyes_up.clone()?;
                Some(EyesUp { from: console.viewer.name.clone(), text })
            }),
            shared: self.sharer().map(|(_, console, share)| SharedScreen {
                from: console.viewer.name.clone(),
                options: share.clone(),
            }),
            letters: self.received(),
            hand_up: self.hand_up,
            sound: limits.chain(by_the_rules).min_by_key(|limit| limit.loudest),
            voice: consoles.iter().find_map(|(_, console)| {
                let line = console.line.as_ref()?;
                Some(VoiceHere {
                    from: console.viewer.name.clone(),
                    stage: line.stage,
                    is_recorded: line.is_recorded,
                })
            }),
            camera: consoles.iter().find_map(|(_, console)| {
                let lens = console.lens.as_ref()?;
                let stage = match lens.stage {
                    LensStage::Looking => return None,
                    LensStage::Asked => CameraStage::Asked,
                    LensStage::On => CameraStage::On,
                };
                let (from, trouble) = (console.viewer.name.clone(), lens.trouble.clone());
                Some(CameraHere { from, stage, trouble })
            }),
            rules: self.rules.as_ref().map(|rules| rules.shown.clone()),
            time: self.time.clone(),
            notes: self.notes.clone(),
        }
    }

    /// Everyone who is connected, by name.
    fn teachers(&self) -> Vec<TeacherHere> {
        let locks_with_a_letter = |session: &SessionId| {
            self.letters.iter().any(|kept| kept.session == *session && kept.letter.locks_input())
        };
        let mut teachers: Vec<TeacherHere> = Vec::new();
        for (session, Attached { viewer, hold, share, .. }) in &self.attached {
            let locks_input = hold.lock_input
                || share.as_ref().is_some_and(|share| share.lock_input)
                || locks_with_a_letter(session);
            let (eyes_up, shares) = (hold.eyes_up.is_some(), share.is_some());
            // An older connection of the same console may not have ended yet.
            if let Some(same) = teachers.iter_mut().find(|same| same.console == viewer.key) {
                same.locks_input |= locks_input;
                same.eyes_up |= eyes_up;
                same.shares |= shares;
            } else {
                let (console, name) = (viewer.key, viewer.name.clone());
                teachers.push(TeacherHere { console, name, locks_input, eyes_up, shares });
            }
        }
        teachers
            .sort_by(|one, other| (&one.name, one.console.0).cmp(&(&other.name, other.console.0)));
        teachers
    }

    /// The oldest comes first. A message that has to stay goes before all others:
    /// it may be the reason why nothing else can be clicked.
    fn received(&self) -> Vec<Received> {
        let received = self.letters.iter().map(|kept| Received {
            from: kept.from.clone(),
            letter: kept.letter.clone(),
            can_close: self.can_close(kept),
        });
        let (staying, others): (Vec<_>, Vec<_>) = received.partition(|letter| !letter.can_close);
        staying.into_iter().chain(others).collect()
    }

    fn publish_status(&self) {
        let mut status = tidy(self.platform.status());
        status.locked = self.locked;
        status.eyes_up = self.shown.eyes_up.is_some();
        status.controlled_by.clone_from(&self.shown.watching.control);
        status.teachers = self.teachers();
        self.status.send_if_modified(|current| {
            let changed = *current != status;
            if changed {
                *current = status;
            }
            changed
        });
    }
}

/// Does something slow without holding up whoever has been asked for it.
pub(crate) fn aside(
    reply: Answering,
    work: impl FnOnce() -> Result<Reply, Refusal> + Send + 'static,
) {
    spawn_blocking(move || {
        let _ = reply.send(work());
    });
}

fn tidy(mut status: StudentStatus) -> StudentStatus {
    status.idle_seconds -= status.idle_seconds % IDLE_STEP;
    status
}

fn take_snapshot(platform: &dyn Platform, monitor: MonitorChoice) -> Result<Reply, Refusal> {
    let failed = |error: &dyn fmt::Display| Refusal::Failed(error.to_string());
    let mut source = platform.open_screen().map_err(|e| failed(&e))?;
    // The first call can report "unchanged" while capture is still starting.
    for _ in 0..10 {
        match source.next_frame(monitor, Duration::from_millis(100)).map_err(|e| failed(&e))? {
            Grab::Frame(frame) => {
                let picture = jpeg::encode(&frame, SNAPSHOT_QUALITY).map_err(|e| failed(&e))?;
                return Ok(Reply::Snapshot(picture));
            }
            Grab::Blocked(ScreenState::NoUser) => return Err(Refusal::NoUser),
            Grab::Blocked(ScreenState::Protected) => return Err(Refusal::ProtectedScreen),
            Grab::Blocked(_) | Grab::Unchanged => {}
        }
    }
    Err(Refusal::Failed("the screen could not be captured".into()))
}
