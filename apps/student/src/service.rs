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
