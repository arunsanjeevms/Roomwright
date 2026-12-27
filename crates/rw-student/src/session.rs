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
