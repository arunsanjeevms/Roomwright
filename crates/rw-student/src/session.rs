//! One console's connection to this PC, from first message to last.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use jiff::Timestamp;
use rw_link::{CloseReason, LinkOptions, LinkSender, Secured};
use rw_proto::{
    Capabilities, Command, Hello, LogFilter, MediaPacket, PowerState, Refusal, Reply, RunCommand,
    SealedCommand, StudentEvent, ToConsole, ToStudent, agree_version, decode, encode,
    frame::Channel,
};
use rw_store::{ActionRecord, Outcome};
use tokio::{net::TcpStream, time::timeout};

use crate::{ConsolePort, EnrolledConsole, Running, SessionId, Viewer, node::Shared};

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

/// Serves an enrolled console until the connection ends.
pub(crate) async fn serve(
    shared: Arc<Shared>,
    secured: Secured<TcpStream>,
    console: EnrolledConsole,
) -> CloseReason {
    let mut hello = Hello::new(shared.name.clone(), shared.capabilities());
    hello.enrolment_proof =
        console.token.as_ref().map(|t| t.prove(secured.binding(), &shared.identity.public()));
    hello.cards = shared.caretaker.cards().await;

    let (sender, mut receiver) = rw_link::start(secured, LinkOptions::default());
    if send(&sender, &ToConsole::Hello(hello)).await.is_err() {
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
    let viewer = Viewer { key: console.key, name: theirs.name, role: console.role };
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
    loop {
        tokio::select! {
            message = receiver.recv() => match message {
                Some((_, bytes)) => {
                    receive(&shared, session, &viewer, &sender, &bytes, &mut filter).await;
                }
                None => break,
            },
            Ok(()) = status.changed() => {
                let event = StudentEvent::Status(status.borrow_and_update().clone());
                let _ = send(&sender, &ToConsole::Event(event)).await;
            }
            Ok(()) = departure.changed() => {
                let event = StudentEvent::Power(departure.borrow_and_update().state());
                let _ = send(&sender, &ToConsole::Event(event)).await;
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
    bytes: &[u8],
    filter: &mut LogFilter,
) {
    match decode(bytes) {
        Ok(ToStudent::Ping(number)) => {
            let _ = send(sender, &ToConsole::Pong(number)).await;
        }
        Ok(ToStudent::Request { id, command }) => {
            // Commands start in the order they came, or a "stop" could overtake
            // its "start". Only waiting for the result happens on the side, so a
            // slow command can't hold up the rest.
            let started = start(shared, session, viewer, &command, filter).await;
            let (shared, viewer, sender) = (Arc::clone(shared), viewer.clone(), sender.clone());
            tokio::spawn(async move {
                let result = started.finish(&shared, &viewer).await;
                let _ = send(&sender, &ToConsole::Reply { id, result }).await;
            });
        }
        // The desk ignores this unless the console was given control.
        Ok(ToStudent::Input(event)) => shared.desk.input(session, event).await,
        // The same goes for these, unless it was allowed to show a screen here.
        Ok(ToStudent::Media(packet)) => shared.desk.picture(session, packet),
        Ok(ToStudent::Hello(_)) => {}
        Err(error) => tracing::warn!(%error, "ignored a message that could not be read"),
    }
}

/// A command the desk is working on, or that was refused right away.
struct Started {
    /// What to log it as, if at all.
    action: Option<&'static str>,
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
        return Started { action: None, result: Err(Refusal::Unsupported) };
    };
    let action = filter.wants(&command, Instant::now()).then(|| command.audit_name());
    let needed = command.required_role();
    let for_all = match command {
        _ if !viewer.role.allows(needed) => {
            return Started { action, result: Err(Refusal::NeedsRole(needed)) };
        }
        // These are about the PC and not about whoever sits there.
        Command::Run(RunCommand::Power(power)) => Some(power),
        Command::Run(RunCommand::StayOn) => None,
        command => {
            let result = shared.desk.start_command(session, command).await;
            return Started { action, result };
        }
    };
    let result = shared.caretaker.start_command(session, viewer.name.clone(), for_all).await;
    Started { action, result }
}

impl Started {
    async fn finish(self, shared: &Shared, viewer: &Viewer) -> Result<Reply, Refusal> {
        let result = match self.result {
            Ok(running) => running.finish().await,
            Err(refusal) => Err(refusal),
        };
        if let Some(action) = self.action {
            shared.record(ActionRecord {
                actor: viewer.name.clone(),
                target: shared.name.clone(),
                action: action.to_owned(),
                detail: String::new(),
                outcome: match &result {
                    Ok(_) => Outcome::Done,
                    Err(refusal) => Outcome::Refused(refusal.to_string()),
                },
            });
        }
        result
    }
}

async fn send(sender: &LinkSender, message: &ToConsole) -> Result<(), rw_link::SendError> {
    match encode(message) {
        Ok(bytes) => sender.send(Channel::Control, bytes).await,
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

    pub(crate) fn record(&self, record: ActionRecord) {
        self.log.write(Timestamp::now(), record);
    }
}
