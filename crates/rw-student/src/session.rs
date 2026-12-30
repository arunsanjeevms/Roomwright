//! One console's connection to this PC, from first message to last.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use rw_link::{CloseReason, LinkOptions, LinkSender, Secured};
use rw_proto::{
    Capabilities, Command, Hello, LogFilter, Logged, MediaPacket, PowerState, Refusal, Reply, Role,
    RunCommand, SealedCommand, StudentEvent, ToConsole, ToStudent, VoicePacket, agree_version,
    decode, encode, frame::Channel,
};
use rw_store::Outcome;
use tokio::{net::TcpStream, sync::watch, time::timeout};

use crate::{
    ConsolePort, Deed, EnrolledConsole, Kind, News, Running, SessionId, Viewer, node::Shared,
};

/// How long the console may take to introduce itself.
const HELLO_LIMIT: Duration = Duration::from_secs(5);

struct NetworkPort(LinkSender);

impl ConsolePort for NetworkPort {
    fn has_room(&self) -> bool {
        self.0.has_room(Channel::Media)
    }

    fn send_media(&self, packet: MediaPacket) -> bool {
        encode(&ToConsole::Media(packet))
            .is_ok_and(|bytes| self.0.try_send(Channel::Media, bytes).is_ok())
    }

    fn send_voice(&self, packet: VoicePacket) {
        if let Ok(bytes) = encode(&ToConsole::Voice(packet)) {
            let _ = self.0.try_send(Channel::Voice, bytes);
        }
    }

    fn send_event(&self, event: StudentEvent) {
        // This channel fills up only if the console has stopped reading, and then
        // the link is about to close.
        if let Ok(bytes) = encode(&ToConsole::Event(event))
            && self.0.try_send(Channel::Control, bytes).is_err()
        {
            tracing::warn!("an event could not be sent");
        }
    }
}

/// Tells a console that isn't enrolled here so, and nothing else.
pub(crate) async fn turn_away(secured: Secured<TcpStream>) {
    let (sender, _receiver) = rw_link::start(secured, LinkOptions::default());
    if send(&sender, Channel::Control, &ToConsole::Stranger).await.is_ok() {
        // The console hangs up when it has read that.
        let _ = timeout(HELLO_LIMIT, sender.closed()).await;
    }
    sender.close();
}

/// Serves an enrolled console until the connection ends.
pub(crate) async fn serve(
    shared: Arc<Shared>,
    secured: Secured<TcpStream>,
    console: EnrolledConsole,
) -> CloseReason {
    let can = Capabilities { camera: console.may_ask_for_camera, ..shared.capabilities() };
    let mut hello = Hello::new(shared.name.clone(), can);
    hello.enrolment_proof =
        console.token.as_ref().map(|t| t.prove(secured.binding(), &shared.identity.public()));
    hello.cards = shared.caretaker.cards().await;
    hello.role = Some(console.role);

    let (sender, mut receiver) = rw_link::start(secured, LinkOptions::default());
    if send(&sender, Channel::Control, &ToConsole::Hello(hello)).await.is_err() {
        return sender.closed().await;
    }
    let first = timeout(HELLO_LIMIT, receiver.recv()).await.ok().flatten();
    let Some(ToStudent::Hello(theirs)) = first.and_then(|(_, bytes)| decode(&bytes).ok()) else {
        tracing::info!(console = %console.name, "the console did not accept this PC");
        sender.close();
        return CloseReason::Local;
    };
    if agree_version(theirs.min_protocol, theirs.max_protocol).is_none() {
        tracing::warn!(console = %console.name, version = %theirs.app_version, "incompatible");
        sender.close();
        return CloseReason::Local;
    }

    // Being greeted means the console has recorded this PC, so the token is spent.
    shared.confirm(&console.key);
    let session = shared.begin(&console.key, &sender);
    let viewer = Viewer {
        key: console.key,
        name: theirs.name,
        role: console.role,
        may_ask_for_camera: console.may_ask_for_camera,
    };
    tracing::info!(console = %viewer.name, role = viewer.role.label(), "console connected");
    shared.desk.attach(session, viewer.clone(), Arc::new(NetworkPort(sender.clone()))).await;

    let mut filter = LogFilter::default();
    let mut status = shared.desk.status();
    status.mark_changed();
    let mut departure = shared.caretaker.departure();
    let is_leaving = matches!(departure.borrow_and_update().state(), PowerState::Leaving { .. });
    if is_leaving {
        departure.mark_changed();
    }
    let mut rules = shared.warden.state();
    rules.mark_changed();
    let mut usage = shared.notekeeper.state();
    usage.mark_changed();
    let mut equipment = shared.stocktaker.state();
    equipment.mark_changed();
    let mut workplaces = match &shared.kind {
        Kind::Server(workplaces) => workplaces.clone(),
        Kind::Pc | Kind::Workplace => watch::channel(Vec::new()).1,
    };
    if !workplaces.borrow().is_empty() {
        workplaces.mark_changed();
    }
    loop {
        tokio::select! {
            message = receiver.recv() => match message {
                Some((channel, bytes)) => {
                    let message = (channel, &*bytes);
                    receive(&shared, session, &viewer, &sender, message, &mut filter).await;
                }
                None => break,
            },
            Ok(()) = status.changed() => {
                let event = StudentEvent::Status(status.borrow_and_update().clone());
                let _ = send(&sender, Channel::Control, &ToConsole::Event(event)).await;
            }
            Ok(()) = departure.changed() => {
                let event = StudentEvent::Power(departure.borrow_and_update().state());
                let _ = send(&sender, Channel::Control, &ToConsole::Event(event)).await;
            }
            Ok(()) = rules.changed() => {
                let event = StudentEvent::Rules(rules.borrow_and_update().clone());
                let _ = send(&sender, Channel::Control, &ToConsole::Event(event)).await;
            }
            Ok(()) = usage.changed() => {
                let event = StudentEvent::Usage(usage.borrow_and_update().clone());
                let _ = send(&sender, Channel::Control, &ToConsole::Event(event)).await;
            }
            Ok(()) = workplaces.changed() => {
                let event = StudentEvent::Workplaces(workplaces.borrow_and_update().clone());
                let _ = send(&sender, Channel::Control, &ToConsole::Event(event)).await;
            }
            Ok(()) = equipment.changed() => {
                let event = StudentEvent::Equipment(equipment.borrow_and_update().clone());
                let _ = send(&sender, Channel::Control, &ToConsole::Event(event)).await;
            }
        }
    }
    shared.desk.detach(session).await;
    shared.finish(&console.key, session);
    let reason = sender.closed().await;
    tracing::info!(console = %viewer.name, ?reason, "console disconnected");
    reason
}

async fn receive(
    shared: &Arc<Shared>,
    session: SessionId,
    viewer: &Viewer,
    sender: &LinkSender,
    (channel, bytes): (Channel, &[u8]),
    filter: &mut LogFilter,
) {
    match decode(bytes) {
        Ok(ToStudent::Ping(number)) => {
            let _ = send(sender, channel, &ToConsole::Pong(number)).await;
        }
        Ok(ToStudent::Request { id, command }) => {
            // Commands start in the order they came, or a "stop" could overtake
            // its "start". Only waiting for the result happens on the side, so a
            // slow command can't hold up the rest.
            let started = start(shared, session, viewer, &command, filter).await;
            let (shared, viewer, sender) = (Arc::clone(shared), viewer.clone(), sender.clone());
            tokio::spawn(async move {
                let result = started.finish(&shared, &viewer).await;
                let _ = send(&sender, channel, &ToConsole::Reply { id, result }).await;
            });
        }
        // The desk ignores this unless the console was given control.
        Ok(ToStudent::Input(event)) => shared.desk.input(session, event).await,
        // The same goes for these, unless it was allowed to show a screen here.
        Ok(ToStudent::Media(packet)) => shared.desk.picture(session, packet),
        Ok(ToStudent::Voice(packet)) => shared.desk.voice(session, packet),
        Ok(ToStudent::Hello(_)) => {}
        Err(error) => tracing::warn!(%error, "ignored a message that could not be read"),
    }
}

/// A command the desk is working on, or that was refused right away.
struct Started {
    /// What to log it as, and what it's about.
    log: (Logged, &'static str, String),
    result: Result<Running, Refusal>,
}

async fn start(
    shared: &Shared,
    session: SessionId,
    viewer: &Viewer,
    command: &SealedCommand,
    filter: &mut LogFilter,
) -> Started {
    let Ok(command) = command.open() else {
        return Started {
            log: (Logged::Never, "", String::new()),
            result: Err(Refusal::Unsupported),
        };
    };
    let logged = filter.sort(&command, Instant::now());
    let log = (logged, command.audit_name(), command.audit_detail());
    let needed = command.required_role();
    let for_all = match command {
        _ if !viewer.role.allows(needed) => {
            return Started { log, result: Err(Refusal::NeedsRole(needed)) };
        }
        // These are about the PC and not about whoever sits there.
        Command::Run(RunCommand::Power(power)) => Some(power),
        Command::Run(RunCommand::StayOn) => None,
        Command::Rules(rules) => {
            let result = shared.warden.start_command(viewer.name.clone(), rules).await;
            return Started { log, result };
        }
        Command::Usage(usage) => {
            let result = shared.notekeeper.start_command(viewer.name.clone(), usage).await;
            return Started { log, result };
        }
        Command::Equipment(equipment) => {
            let result = shared.stocktaker.start_command(viewer.name.clone(), equipment).await;
            return Started { log, result };
        }
        Command::System => {
            let deed = Deed::LookedUpPc { and_people: viewer.role == Role::Admin };
            shared.desk.tell(News { from: viewer.name.clone(), deed }).await;
            return Started { log, result: Ok(shared.caretaker.report(viewer.role)) };
        }
        command => {
            let result = shared.desk.start_command(session, command).await;
            return Started { log, result };
        }
    };
    let result = shared.caretaker.start_command(session, viewer.name.clone(), for_all).await;
    Started { log, result }
}

impl Started {
    async fn finish(self, shared: &Shared, viewer: &Viewer) -> Result<Reply, Refusal> {
        let result = match self.result {
            Ok(running) => running.finish().await,
            Err(refusal) => Err(refusal),
        };
        let (logged, action, detail) = self.log;
        if logged.after(Some(result.as_ref())) {
            let outcome = match &result {
                Ok(_) => Outcome::Done,
                Err(refusal) => Outcome::Refused(refusal.to_string()),
            };
            shared.log.note(&viewer.name, action, detail, outcome);
        }
        result
    }
}

/// An answer takes the way that its question came, so files never hold up the rest.
async fn send(
    sender: &LinkSender,
    channel: Channel,
    message: &ToConsole,
) -> Result<(), rw_link::SendError> {
    match encode(message) {
        Ok(bytes) => sender.send(channel, bytes).await,
        Err(error) => {
            tracing::error!(%error, "a message could not be encoded");
            Ok(())
        }
    }
}

impl Shared {
    fn capabilities(&self) -> Capabilities {
        Capabilities { dry_run: self.dry_run, ..self.media }
    }
}
