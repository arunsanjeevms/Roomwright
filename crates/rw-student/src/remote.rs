//! Lets the desk run in another process than the network.
//!
//! On a real PC a service owns the network and the keys, and an agent runs in the
//! session of whoever is signed in. They talk through two pipes that only the
//! agent inherits, so there is no door that another program could knock on.
//!
//! The service side looks like an ordinary desk. While nobody is signed in it
//! remembers what the consoles want, and passes it on to the next agent.

use std::{
    collections::{HashMap, HashSet},
    io,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use rw_proto::{
    CallId, CameraCommand, CameraEvent, CameraId, CameraOff, Command, HelpCommand, Hold, HungUp,
    InputEvent, Letter, LookCommand, MediaPacket, RecordOptions, Refusal, Reply, RunCommand,
    ScreenState, SealedCommand, ShareCommand, ShareEvent, ShareOptions, StreamId, StudentEvent,
    StudentStatus, TalkCommand, TerminalCommand, TerminalEvent, TerminalId, ViewOptions,
    VoiceCommand, VoiceEvent, VoicePacket, WallOptions, decode, encode,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{mpsc, watch},
    task::{JoinHandle, JoinSet},
};

use crate::{
    ConsolePort, Desk, DeskHandle, Leaving, News, NotesShown, Platform, RulesHere, SessionId,
    TimeLeft, Viewer,
    desk::{Answering, Order},
    tally::Glance,
    warden::ToWarden,
};

/// Pictures on their way to one console. With fewer the agent waits too often,
/// and with more they arrive late.
const PICTURES_AHEAD: u32 = 2;
/// Pictures of a shared screen on their way to the agent. It asks for a complete
/// one after missing any.
const SHARED_AHEAD: u32 = 8;
/// Moments of a voice on their way to the agent: a second. Whatever is older isn't worth
/// hearing any more.
const VOICE_AHEAD: u32 = 25;
/// Larger messages mean that the two sides no longer understand each other.
const LARGEST_MESSAGE: usize = 64 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
enum ToAgent {
    Attach {
        session: SessionId,
        viewer: Viewer,
    },
    Detach(SessionId),
    Run {
        id: u32,
        session: SessionId,
        command: SealedCommand,
    },
    Input {
        session: SessionId,
        event: InputEvent,
    },
    /// One more picture may be sent to this console.
    Room(SessionId),
    /// A picture of the screen that this console shows here.
    Picture {
        session: SessionId,
        packet: MediaPacket,
    },
    Voice {
        session: SessionId,
        packet: VoicePacket,
    },
    /// A countdown that the student has to see, or none.
    Announce(Option<Leaving>),
    Rules(Option<Box<RulesHere>>),
    Time(Option<TimeLeft>),
    Notes(Option<NotesShown>),
    Tell(News),
}

#[derive(Debug, Serialize, Deserialize)]
enum FromAgent {
    Status(StudentStatus),
    Reply { id: u32, result: Result<Reply, Refusal> },
    Media { session: SessionId, packet: MediaPacket },
    Event { session: SessionId, event: StudentEvent },
    Voice { session: SessionId, packet: VoicePacket },
    ToWarden(ToWarden),
    ToNotekeeper(Glance),
}

async fn write<T: Serialize>(to: &mut (impl AsyncWrite + Unpin), message: &T) -> io::Result<()> {
    let bytes = encode(message).map_err(io::Error::other)?;
    let length = u32::try_from(bytes.len()).map_err(io::Error::other)?;
    let mut whole = Vec::with_capacity(bytes.len() + 4);
    whole.extend_from_slice(&length.to_le_bytes());
    whole.extend_from_slice(&bytes);
    to.write_all(&whole).await?;
    to.flush().await
}

/// `None` when the other side has closed the pipe.
async fn read<T: DeserializeOwned>(from: &mut (impl AsyncRead + Unpin)) -> io::Result<Option<T>> {
    let mut length = [0; 4];
    match from.read_exact(&mut length).await {
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(None),
        read => read?,
    };
    let length = u32::from_le_bytes(length) as usize;
    if length > LARGEST_MESSAGE {
        return Err(io::Error::other("a message was too large"));
    }
    let mut bytes = vec![0; length];
    from.read_exact(&mut bytes).await?;
    decode(&bytes).map(Some).map_err(io::Error::other)
}

// ---- The agent's side

/// A console as the agent sees it: the pipe, and how much room there is.
struct PipePort {
    session: SessionId,
    out: mpsc::UnboundedSender<FromAgent>,
    room: Arc<AtomicU32>,
}

impl ConsolePort for PipePort {
    fn has_room(&self) -> bool {
        self.room.load(Ordering::Relaxed) > 0 && !self.out.is_closed()
    }

    fn send_media(&self, packet: MediaPacket) -> bool {
        let take = |room: u32| room.checked_sub(1);
        if self.room.try_update(Ordering::Relaxed, Ordering::Relaxed, take).is_err() {
            return false;
        }
        self.out.send(FromAgent::Media { session: self.session, packet }).is_ok()
    }

    fn send_voice(&self, packet: VoicePacket) {
        let _ = self.out.send(FromAgent::Voice { session: self.session, packet });
    }

    fn send_event(&self, event: StudentEvent) {
        let _ = self.out.send(FromAgent::Event { session: self.session, event });
    }
}

/// Runs a desk for the service at the other end of the pipes, until it hangs up.
/// `started` gets the desk, so that the student's windows can use it.
pub async fn run_agent(
    platform: Arc<dyn Platform>,
    from_service: impl AsyncRead + Unpin,
    mut to_service: impl AsyncWrite + Unpin + Send + 'static,
    started: impl FnOnce(DeskHandle),
) -> io::Result<()> {
    let desk = Desk::start(platform);
    started(desk.clone());
    let (out, mut waiting) = mpsc::unbounded_channel::<FromAgent>();
    // Whatever ends this function ends these too, and with them the pipes.
    let mut helpers = JoinSet::new();
    helpers.spawn(async move {
        while let Some(message) = waiting.recv().await {
            if write(&mut to_service, &message).await.is_err() {
                return;
            }
        }
    });
    let mut status = desk.status();
    let _ = out.send(FromAgent::Status(status.borrow_and_update().clone()));
    helpers.spawn({
        let out = out.clone();
        async move {
            while status.changed().await.is_ok() {
                let now = status.borrow_and_update().clone();
                if out.send(FromAgent::Status(now)).is_err() {
                    return;
                }
            }
        }
    });

    let (warden, mut to_warden) = mpsc::channel(16);
    helpers.spawn({
        let out = out.clone();
        async move {
            while let Some(message) = to_warden.recv().await {
                if out.send(FromAgent::ToWarden(message)).is_err() {
                    return;
                }
            }
        }
    });

    let (notekeeper, mut glances) = mpsc::channel(16);
    helpers.spawn({
        let out = out.clone();
        async move {
            while let Some(glance) = glances.recv().await {
                if out.send(FromAgent::ToNotekeeper(glance)).is_err() {
                    return;
                }
            }
        }
    });

    let mut rooms: HashMap<SessionId, Arc<AtomicU32>> = HashMap::new();
    let mut from_service = BufReader::new(from_service);
    let result = loop {
        let message = match read(&mut from_service).await {
            Ok(Some(message)) => message,
            Ok(None) => break Ok(()),
            Err(error) => break Err(error),
        };
        match message {
            ToAgent::Attach { session, viewer } => {
                let room = Arc::new(AtomicU32::new(PICTURES_AHEAD));
                rooms.insert(session, Arc::clone(&room));
                desk.attach(
                    session,
                    viewer,
                    Arc::new(PipePort { session, out: out.clone(), room }),
                )
                .await;
            }
            ToAgent::Detach(session) => {
                rooms.remove(&session);
                desk.detach(session).await;
            }
            ToAgent::Room(session) => {
                if let Some(room) = rooms.get(&session) {
                    room.fetch_add(1, Ordering::Relaxed);
                }
            }
            ToAgent::Input { session, event } => desk.input(session, event).await,
            ToAgent::Picture { session, packet } => desk.picture(session, packet),
            ToAgent::Voice { session, packet } => desk.voice(session, packet),
            ToAgent::Announce(leaving) => desk.announce(leaving).await,
            ToAgent::Rules(rules) => desk.rules(rules.map(|rules| *rules), warden.clone()).await,
            ToAgent::Time(time) => desk.time(time).await,
            ToAgent::Notes(notes) => desk.notes(notes, notekeeper.clone()).await,
            ToAgent::Tell(news) => desk.tell(news).await,
            ToAgent::Run { id, session, command } => {
                let running = match command.open() {
                    Ok(command) => desk.start_command(session, command).await,
                    Err(_) => Err(Refusal::Unsupported),
                };
                let out = out.clone();
                tokio::spawn(async move {
                    let result = match running {
                        Ok(running) => running.finish().await,
                        Err(refusal) => Err(refusal),
                    };
                    let _ = out.send(FromAgent::Reply { id, result });
                });
            }
        }
    };
    // The desk lets go of the keyboard and closes its windows by itself once
    // nobody holds it any more.
    for session in rooms.into_keys() {
        desk.detach(session).await;
    }
    result
}

// ---- The service's side

/// The two ends of the pipes to one agent.
struct Agent {
    from: Box<dyn AsyncRead + Unpin + Send>,
    to: Box<dyn AsyncWrite + Unpin + Send>,
    /// Ends when the agent does.
    gone: watch::Sender<()>,
}

/// What a console wants, so that the next agent can be told.
struct Known {
    viewer: Viewer,
    port: Arc<dyn ConsolePort>,
    pictures: mpsc::UnboundedSender<MediaPacket>,
    delivery: JoinHandle<()>,
    wall: Option<WallOptions>,
    views: HashMap<StreamId, ViewOptions>,
    recording: Option<RecordOptions>,
    hold: Hold,
    /// Messages that stay open until they are taken away.
    staying: Vec<Letter>,
    share: Option<ShareOptions>,
    loudest: Option<u8>,
    /// The teacher speaks. The next agent plays it too.
    speech: Option<CallId>,
    /// A call that is only about whoever is signed in now.
    call: Option<CallId>,
    /// The same for the camera.
    camera: Option<CameraId>,
    /// Command lines that are open in the current agent. They end with it.
    terminals: HashSet<TerminalId>,
}

impl Drop for Known {
    fn drop(&mut self) {
        self.delivery.abort();
    }
}

struct Connected {
    out: mpsc::UnboundedSender<ToAgent>,
    /// Pictures of shared screens that aren't written to the pipe yet.
    shared: Arc<AtomicU32>,
    /// The same for voices.
    voices: Arc<AtomicU32>,
    tasks: [JoinHandle<()>; 2],
    _gone: watch::Sender<()>,
}

impl Drop for Connected {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// Connects the network to whichever agent is running.
#[derive(Clone)]
pub struct Switchboard {
    desk: DeskHandle,
    agents: mpsc::Sender<Agent>,
}

impl Switchboard {
    pub fn start() -> Self {
        let (orders, inbox) = mpsc::channel(64);
        let (agents, new_agents) = mpsc::channel(1);
        let (publish, status) = watch::channel(nobody());
        let (reports, from_agent) = mpsc::channel(64);
        let board = Board {
            sessions: HashMap::new(),
            leaving: None,
            rules: None,
            time: None,
            warden: None,
            notes: None,
            notekeeper: None,
            agent: None,
            number: 0,
            waiting: HashMap::new(),
            next: 0,
            status: publish,
            reports,
        };
        tokio::spawn(board.work(inbox, new_agents, from_agent));
        Self { desk: DeskHandle { orders, status }, agents }
    }

    /// What the network uses. It stays the same whoever is signed in.
    pub fn desk(&self) -> DeskHandle {
        self.desk.clone()
    }

    /// Hands over the pipes to a new agent, which takes the place of an older
    /// one. Returns once that agent has gone. Giving up waiting sends it away.
    pub async fn serve(
        &self,
        from: impl AsyncRead + Unpin + Send + 'static,
        to: impl AsyncWrite + Unpin + Send + 'static,
    ) {
        let (gone, mut ended) = watch::channel(());
        let agent = Agent { from: Box::new(from), to: Box::new(to), gone };
        if self.agents.send(agent).await.is_ok() {
            // It only ever ends with an error, when the other half is dropped.
            let _ = ended.changed().await;
        }
    }
}

fn nobody() -> StudentStatus {
    StudentStatus { screen: ScreenState::NoUser, ..StudentStatus::default() }
}

/// A command that the agent hasn't answered yet.
struct Waiting {
    reply: Answering,
    /// What the next agent must not try again if this one couldn't.
    lasts: Option<(SessionId, Lasting)>,
}

#[derive(Clone, Copy)]
enum Lasting {
    Share,
    Speech,
}

struct Board {
    sessions: HashMap<SessionId, Known>,
    leaving: Option<Leaving>,
    rules: Option<Box<RulesHere>>,
    time: Option<TimeLeft>,
    warden: Option<mpsc::Sender<ToWarden>>,
    notes: Option<NotesShown>,
    notekeeper: Option<mpsc::Sender<Glance>>,
    agent: Option<Connected>,
    /// Tells a report by the current agent from a late one by its predecessor.
    number: u64,
    waiting: HashMap<u32, Waiting>,
    next: u32,
    status: watch::Sender<StudentStatus>,
    reports: mpsc::Sender<(u64, Option<FromAgent>)>,
}

impl Board {
    async fn work(
        mut self,
        mut inbox: mpsc::Receiver<Order>,
        mut agents: mpsc::Receiver<Agent>,
        mut from_agent: mpsc::Receiver<(u64, Option<FromAgent>)>,
    ) {
        loop {
            tokio::select! {
                order = inbox.recv() => match order {
                    Some(order) => self.pass_on(order),
                    None => break,
                },
                Some(agent) = agents.recv() => self.welcome(agent),
                Some((number, report)) = from_agent.recv() => {
                    if number == self.number {
                        self.hear(report);
                    }
                }
            }
        }
    }

    fn delivery(
        &self,
        session: SessionId,
        port: &Arc<dyn ConsolePort>,
    ) -> (mpsc::UnboundedSender<MediaPacket>, JoinHandle<()>) {
        let (pictures, waiting) = mpsc::unbounded_channel();
        let agent = self.agent.as_ref().map(|agent| agent.out.clone());
        (pictures, tokio::spawn(deliver(session, Arc::clone(port), waiting, agent)))
    }

    fn tell(&self, message: ToAgent) {
        if let Some(agent) = &self.agent {
            let _ = agent.out.send(message);
        }
    }

    fn pass_on(&mut self, order: Order) {
        match order {
            Order::Attach { session, viewer, port } => {
                let (pictures, delivery) = self.delivery(session, &port);
                let known = Known {
                    viewer: viewer.clone(),
                    port,
                    pictures,
                    delivery,
                    wall: None,
                    recording: None,
                    views: HashMap::new(),
                    hold: Hold::default(),
                    staying: Vec::new(),
                    share: None,
                    loudest: None,
                    speech: None,
                    call: None,
                    camera: None,
                    terminals: HashSet::new(),
                };
                self.sessions.insert(session, known);
                self.tell(ToAgent::Attach { session, viewer });
            }
            Order::Detach(session) => {
                self.sessions.remove(&session);
                self.tell(ToAgent::Detach(session));
            }
            Order::Input { session, event } => self.tell(ToAgent::Input { session, event }),
            Order::Run { session, command, reply } => self.run(session, command, reply),
            Order::Picture { session, packet } => {
                if let Some(agent) = &self.agent
                    && agent.shared.load(Ordering::Relaxed) < SHARED_AHEAD
                {
                    agent.shared.fetch_add(1, Ordering::Relaxed);
                    self.tell(ToAgent::Picture { session, packet });
                }
            }
            Order::Voice { session, packet } => {
                if let Some(agent) = &self.agent
                    && agent.voices.load(Ordering::Relaxed) < VOICE_AHEAD
                {
                    agent.voices.fetch_add(1, Ordering::Relaxed);
                    self.tell(ToAgent::Voice { session, packet });
                }
            }
            Order::Announce(leaving) => {
                self.leaving.clone_from(&leaving);
                self.tell(ToAgent::Announce(leaving));
            }
            Order::Rules(rules, warden) => {
                self.rules.clone_from(&rules);
                self.warden = Some(warden);
                self.tell(ToAgent::Rules(rules));
            }
            Order::Time(time) => {
                self.time.clone_from(&time);
                self.tell(ToAgent::Time(time));
            }
            Order::Notes(notes, keeper) => {
                self.notes.clone_from(&notes);
                self.notekeeper = Some(keeper);
                self.tell(ToAgent::Notes(notes));
            }
            Order::Tell(news) => self.tell(ToAgent::Tell(news)),
            Order::CatchUp(done) => {
                let _ = done.send(());
            }
            // The student's windows, the guard and the camera belong to the agent.
            Order::Student(_)
            | Order::Caught(_)
            | Order::RefreshShare
            | Order::TerminalEnded(..)
            | Order::CameraFound { .. }
            | Order::CameraTrouble { .. } => {}
        }
    }

    fn run(&mut self, session: SessionId, command: Command, reply: Answering) {
        let lasting = self.remember(session, &command);
        let lasts = match command {
            Command::Share(_) => Some((session, Lasting::Share)),
            Command::Voice(VoiceCommand::Speak(_)) => Some((session, Lasting::Speech)),
            _ => None,
        };
        if self.agent.is_none() {
            // It happens as soon as someone signs in.
            let _ = reply.send(if lasting { Ok(Reply::Done) } else { Err(Refusal::NoUser) });
            return;
        }
        if let Some(known) = self.sessions.get_mut(&session) {
            match command {
                Command::Terminal(TerminalCommand::Open { id, .. }) => {
                    known.terminals.insert(id);
                }
                Command::Terminal(TerminalCommand::Close(id)) => {
                    known.terminals.remove(&id);
                }
                Command::Voice(VoiceCommand::Call(call)) => known.call = Some(call),
                Command::Camera(CameraCommand::Ask(options)) => known.camera = Some(options.id),
                _ => {}
            }
        }
        match SealedCommand::new(&command) {
            Ok(command) => {
                let id = self.next;
                self.next = self.next.wrapping_add(1);
                self.waiting.insert(id, Waiting { reply, lasts });
                self.tell(ToAgent::Run { id, session, command });
            }
            Err(error) => {
                let _ = reply.send(Err(Refusal::Failed(error.to_string())));
            }
        }
    }

    /// Keeps what stays true until the console says otherwise. Returns whether
    /// this command is of that kind.
    fn remember(&mut self, session: SessionId, command: &Command) -> bool {
        let Some(known) = self.sessions.get_mut(&session) else {
            return false;
        };
        match command {
            Command::Look(LookCommand::WatchWall(options)) => known.wall = Some(*options),
            Command::Look(LookCommand::StopWall) => known.wall = None,
            Command::Look(LookCommand::Record(options)) => known.recording = Some(*options),
            Command::Look(LookCommand::StopRecording) => known.recording = None,
            Command::Look(LookCommand::OpenView(options)) => {
                known.views.insert(options.stream, *options);
            }
            Command::Look(LookCommand::CloseView(stream)) => {
                known.views.remove(stream);
            }
            Command::Look(LookCommand::Refresh(_)) => {}
            Command::Help(HelpCommand::Hold(hold)) => known.hold = hold.clone(),
            Command::Talk(TalkCommand::Send(letter)) if letter.stays_open() => {
                known.staying.retain(|old| old.id != letter.id);
                known.staying.push(letter.clone());
            }
            Command::Talk(TalkCommand::Withdraw(id)) => {
                known.staying.retain(|letter| letter.id != *id);
            }
            Command::Share(ShareCommand::Show(options)) => known.share = Some(options.clone()),
            Command::Share(ShareCommand::Stop) => known.share = None,
            Command::Run(RunCommand::LimitVolume(loudest)) => known.loudest = *loudest,
            Command::Voice(VoiceCommand::Speak(call)) => known.speech = Some(*call),
            Command::Voice(VoiceCommand::End(call)) => {
                known.speech.take_if(|speech| speech == call);
                known.call.take_if(|known| known == call);
            }
            Command::Camera(CameraCommand::End(camera)) => {
                known.camera.take_if(|known| known == camera);
            }
            _ => return false,
        }
        true
    }

    fn welcome(&mut self, agent: Agent) {
        self.farewell();
        self.number += 1;
        let number = self.number;
        let Agent { from, mut to, gone } = agent;
        let (out, mut waiting) = mpsc::unbounded_channel::<ToAgent>();
        let (shared, voices) = (Arc::<AtomicU32>::default(), Arc::<AtomicU32>::default());
        let writer = tokio::spawn({
            let (shared, voices) = (Arc::clone(&shared), Arc::clone(&voices));
            async move {
                while let Some(message) = waiting.recv().await {
                    if write(&mut to, &message).await.is_err() {
                        return;
                    }
                    match message {
                        ToAgent::Picture { .. } => shared.fetch_sub(1, Ordering::Relaxed),
                        ToAgent::Voice { .. } => voices.fetch_sub(1, Ordering::Relaxed),
                        _ => 0,
                    };
                }
            }
        });
        let (reports, unwanted) = (self.reports.clone(), gone.clone());
        let reader = tokio::spawn(async move {
            let mut from = BufReader::new(from);
            loop {
                let report = tokio::select! {
                    report = read(&mut from) => report.unwrap_or_else(|error| {
                        tracing::warn!(%error, "the agent could not be understood");
                        None
                    }),
                    // Whoever brought this agent no longer wants it.
                    () = unwanted.closed() => None,
                };
                let is_end = report.is_none();
                if reports.send((number, report)).await.is_err() || is_end {
                    return;
                }
            }
        });
        self.agent = Some(Connected { out, shared, voices, tasks: [reader, writer], _gone: gone });

        // Catch up with everything the consoles have asked for so far.
        let mut again: Vec<(SessionId, Command)> = Vec::new();
        let sessions: Vec<SessionId> = self.sessions.keys().copied().collect();
        for session in sessions {
            // A fresh delivery, so that room promised to the old agent isn't
            // counted twice.
            let Some(port) = self.sessions.get(&session).map(|known| Arc::clone(&known.port))
            else {
                continue;
            };
            let (pictures, delivery) = self.delivery(session, &port);
            let Some(known) = self.sessions.get_mut(&session) else {
                continue;
            };
            known.pictures = pictures;
            std::mem::replace(&mut known.delivery, delivery).abort();
            let viewer = known.viewer.clone();
            again.extend(known.wall.map(|o| (session, Command::Look(LookCommand::WatchWall(o)))));
            again.extend(known.recording.map(|o| (session, Command::Look(LookCommand::Record(o)))));
            again.extend(
                known.views.values().map(|o| (session, Command::Look(LookCommand::OpenView(*o)))),
            );
            if !known.hold.is_nothing() {
                let hold = HelpCommand::Hold(known.hold.clone());
                again.push((session, Command::Help(hold)));
            }
            let staying = known.staying.iter().cloned().map(TalkCommand::Send);
            again.extend(staying.map(|letter| (session, Command::Talk(letter))));
            let share = known.share.clone().map(ShareCommand::Show);
            again.extend(share.map(|share| (session, Command::Share(share))));
            if known.loudest.is_some() {
                let limit = RunCommand::LimitVolume(known.loudest);
                again.push((session, Command::Run(limit)));
            }
            let speech = known.speech.map(VoiceCommand::Speak);
            again.extend(speech.map(|speech| (session, Command::Voice(speech))));
            self.tell(ToAgent::Attach { session, viewer });
        }
        if self.leaving.is_some() {
            self.tell(ToAgent::Announce(self.leaving.clone()));
        }
        if self.rules.is_some() {
            self.tell(ToAgent::Rules(self.rules.clone()));
        }
        if self.time.is_some() {
            self.tell(ToAgent::Time(self.time.clone()));
        }
        if self.notes.is_some() {
            self.tell(ToAgent::Notes(self.notes.clone()));
        }
        for (session, command) in again {
            let (reply, _) = tokio::sync::oneshot::channel();
            self.run(session, command, reply);
        }
    }

    fn farewell(&mut self) {
        if self.agent.take().is_some() {
            for (_, waiting) in self.waiting.drain() {
                let _ = waiting.reply.send(Err(Refusal::NoUser));
            }
            for known in self.sessions.values_mut() {
                for id in known.terminals.drain() {
                    let ended = StudentEvent::Terminal(TerminalEvent::Ended(id));
                    known.port.send_event(ended);
                }
                if let Some(call) = known.call.take() {
                    let ended = VoiceEvent::Ended { call, why: HungUp::SignedOut };
                    known.port.send_event(StudentEvent::Voice(ended));
                }
                if let Some(camera) = known.camera.take() {
                    let ended = CameraEvent::Ended { camera, why: CameraOff::SignedOut };
                    known.port.send_event(StudentEvent::Camera(ended));
                }
            }
            self.status.send_replace(nobody());
        }
    }

    fn hear(&mut self, report: Option<FromAgent>) {
        match report {
            None => self.farewell(),
            Some(FromAgent::Status(status)) => {
                self.status.send_replace(status);
            }
            Some(FromAgent::Reply { id, result }) => {
                let Some(waiting) = self.waiting.remove(&id) else { return };
                if result.is_err()
                    && let Some((session, what)) = waiting.lasts
                {
                    self.forget(session, what);
                }
                let _ = waiting.reply.send(result);
            }
            Some(FromAgent::Media { session, packet }) => {
                if let Some(known) = self.sessions.get(&session) {
                    let _ = known.pictures.send(packet);
                }
            }
            Some(FromAgent::Event { session, event }) => {
                if let StudentEvent::Share(ShareEvent::Closed(offer)) = event
                    && let Some(known) = self.sessions.get_mut(&session)
                {
                    // The next agent must not open what the student has closed. A newer
                    // offer may be on its way to them.
                    known.share = known.share.take().filter(|share| share.offer != offer);
                }
                if let Some(known) = self.sessions.get_mut(&session) {
                    match &event {
                        StudentEvent::Terminal(TerminalEvent::Ended(id)) => {
                            known.terminals.remove(id);
                        }
                        StudentEvent::Voice(VoiceEvent::Ended { call, .. }) => {
                            known.call.take_if(|known| known == call);
                        }
                        StudentEvent::Camera(CameraEvent::Ended { camera, .. }) => {
                            known.camera.take_if(|known| known == camera);
                        }
                        _ => {}
                    }
                    known.port.send_event(event);
                }
            }
            Some(FromAgent::Voice { session, packet }) => {
                if let Some(known) = self.sessions.get(&session) {
                    known.port.send_voice(packet);
                }
            }
            Some(FromAgent::ToWarden(message)) => {
                let sent = self.warden.as_ref().map(|warden| warden.try_send(message));
                if !matches!(sent, Some(Ok(()))) {
                    tracing::warn!("the agent had something to say about rules in vain");
                }
            }
            Some(FromAgent::ToNotekeeper(glance)) => {
                if let Some(keeper) = &self.notekeeper {
                    // One that finds no room is missed, but the next one follows soon.
                    let _ = keeper.try_send(glance);
                }
            }
        }
    }

    /// The next agent must not open what this one couldn't.
    fn forget(&mut self, session: SessionId, what: Lasting) {
        if let Some(known) = self.sessions.get_mut(&session) {
            match what {
                Lasting::Share => known.share = None,
                Lasting::Speech => known.speech = None,
            }
        }
    }
}

/// Sends pictures to one console, and tells the agent whenever there is room for
/// another. A slow console then never holds up the others.
async fn deliver(
    session: SessionId,
    port: Arc<dyn ConsolePort>,
    mut waiting: mpsc::UnboundedReceiver<MediaPacket>,
    agent: Option<mpsc::UnboundedSender<ToAgent>>,
) {
    while let Some(packet) = waiting.recv().await {
        while !port.has_room() {
            tokio::time::sleep(Duration::from_millis(4)).await;
        }
        port.send_media(packet);
        if let Some(agent) = &agent {
            let _ = agent.send(ToAgent::Room(session));
        }
    }
}
