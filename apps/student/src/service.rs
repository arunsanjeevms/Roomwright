//! What runs all the time, whether or not anyone is signed in: the network, the
//! keys, and whatever keeps an agent running for the student.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, bail};
use rw_link::{Backoff, EnrolmentFile, Identity};
use rw_media::h264;
use rw_proto::Capabilities;
use rw_store::SettingsFile;
use rw_student::{Desk, DeskHandle, Node, NodeConfig, SimulatedPc, StudentSettings, Switchboard};
use rw_win::{
    folders,
    secrets::{Scope, SecretFile},
    session, system,
};
use tokio::{fs::File, sync::watch, task::spawn_blocking, time::timeout};
use zeroize::Zeroizing;

use crate::Practice;

pub const SERVICE_NAME: &str = "RoomwrightStudent";
pub const AGENT_PROGRAM: &str = "roomwright-agent.exe";

/// An agent that ran for this long wasn't failing at the start.
const RAN_WELL: Duration = Duration::from_secs(30);
/// Windows usually says when someone signs in. This is for when it doesn't.
const LOOK_AGAIN: Duration = Duration::from_secs(5);

/// Longer than an agent is given to end by itself.
const GOODBYE: Duration = Duration::from_secs(4);

/// Who sits at this PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seat {
    /// Whoever is signed in. Only a service can do this.
    SignedInUser(Practice),
    /// The person who started this program.
    ThisUser(Practice),
    /// Nobody: a made-up student without any windows.
    MadeUp(u32),
}

impl Seat {
    fn is_careful(self) -> bool {
        match self {
            Self::SignedInUser(practice) | Self::ThisUser(practice) => practice.careful,
            Self::MadeUp(_) => true,
        }
    }
}

pub struct ServiceOptions {
    /// Holds the settings, the key and the action log.
    pub folder: PathBuf,
    /// The computer's own name unless given.
    pub name: Option<String>,
    /// Overrides the address in the settings.
    pub listen: Option<SocketAddr>,
    pub seat: Seat,
}

/// The student side, for as long as this is held.
pub struct Service {
    node: Node,
    /// Counts sign-ins, sign-outs and switches.
    changes: watch::Sender<u64>,
    keeper: Option<tokio::task::JoinHandle<()>>,
}

impl Service {
    pub async fn start(options: ServiceOptions) -> anyhow::Result<Self> {
        let ServiceOptions { folder, name, listen, seat } = options;
        let name = match name {
            Some(name) => name,
            None => system::computer_name()?,
        };
        let identity = identity(&folder)?;
        let changes = watch::Sender::new(0);
        let (desk, keeper): (DeskHandle, _) = match seat {
            Seat::MadeUp(seed) => (Desk::start(Arc::new(SimulatedPc::new(seed))), None),
            Seat::SignedInUser(practice) | Seat::ThisUser(practice) => {
                let agent = std::env::current_exe()?.with_file_name(AGENT_PROGRAM);
                if !agent.is_file() {
                    bail!("{} is missing. Install Roomwright again", agent.display());
                }
                let board = Switchboard::start();
                let desk = board.desk();
                let as_user = matches!(seat, Seat::SignedInUser(_));
                let keeper = keep_agent(board, agent, practice, as_user, changes.subscribe());
                (desk, Some(tokio::spawn(keeper)))
            }
        };
        let support = spawn_blocking(h264::probe).await.unwrap_or_default();
        let config = NodeConfig {
            name,
            folder,
            listen,
            media: Capabilities {
                h264_encode: support.encode,
                h264_decode: support.decode,
                dry_run: seat.is_careful(),
            },
            dry_run: seat.is_careful(),
        };
        let node = Node::start(config, identity, desk).await?;
        tracing::info!(address = %node.address(), "waiting for consoles");
        Ok(Self { node, changes, keeper })
    }

    pub fn node(&self) -> &Node {
        &self.node
    }

    /// Someone signed in or out, or switched to another account.
    pub fn session_changed(&self) {
        self.changes.send_modify(|count| *count += 1);
    }

    pub async fn stop(self) {
        // The keeper takes this as its sign to stop, and says goodbye to the agent.
        drop(self.changes);
        if let Some(keeper) = self.keeper
            && timeout(GOODBYE, keeper).await.is_err()
        {
            tracing::warn!("the agent took too long to end");
        }
        self.node.stop().await;
    }
}
