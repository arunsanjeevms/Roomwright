//! Lets the desk run in another process than the network.
//!
//! On a real PC a service owns the network and the keys, and an agent runs in the
//! session of whoever is signed in. They talk through two pipes that only the
//! agent inherits, so there is no door that another program could knock on.
//!
//! The service side looks like an ordinary desk. While nobody is signed in it
//! remembers what the consoles want, and passes it on to the next agent.

use std::{
    collections::HashMap,
    io,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use rw_proto::{
    Command, HelpCommand, Hold, InputEvent, LookCommand, MediaPacket, Refusal, Reply, ScreenState,
    SealedCommand, StreamId, StudentEvent, StudentStatus, ViewOptions, WallOptions, decode, encode,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{mpsc, watch},
    task::{JoinHandle, JoinSet},
};

use crate::{
    ConsolePort, Desk, DeskHandle, Platform, SessionId, Viewer,
    desk::{Answering, Order},
};

/// Pictures on their way to one console. With fewer the agent waits too often,
/// and with more they arrive late.
const PICTURES_AHEAD: u32 = 2;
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
}

#[derive(Debug, Serialize, Deserialize)]
enum FromAgent {
    Status(StudentStatus),
    Reply { id: u32, result: Result<Reply, Refusal> },
    Media { session: SessionId, packet: MediaPacket },
    Event { session: SessionId, event: StudentEvent },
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

    fn send_event(&self, event: StudentEvent) {
        let _ = self.out.send(FromAgent::Event { session: self.session, event });
    }
}
