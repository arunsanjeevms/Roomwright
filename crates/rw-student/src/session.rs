//! One console's connection to this PC, from first message to last.

use std::{sync::Arc, time::Duration};

use jiff::Timestamp;
use rw_link::{CloseReason, LinkOptions, LinkSender, Secured};
use rw_proto::{
    Capabilities, Command, Hello, LookCommand, MediaPacket, Refusal, Reply, SealedCommand,
    StudentEvent, ToConsole, ToStudent, agree_version, decode, encode, frame::Channel,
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

    let mut wall_logged = false;
    let mut status = shared.desk.status();
    status.mark_changed();
    loop {
        tokio::select! {
            message = receiver.recv() => match message {
                Some((_, bytes)) => {
                    receive(&shared, session, &viewer, &sender, &bytes, &mut wall_logged).await;
                }
                None => break,
            },
            Ok(()) = status.changed() => {
                let event = StudentEvent::Status(status.borrow_and_update().clone());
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
