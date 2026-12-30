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
use rw_student::{
    Desk, DeskHandle, EnrolledConsole, Machine, Node, NodeConfig, SimulatedPc, StudentSettings,
    Switchboard,
};
use rw_win::{
    folders,
    secrets::{Scope, SecretFile},
    session, system,
};
use tokio::{fs::File, sync::watch, task::spawn_blocking, time::timeout};
use zeroize::Zeroizing;

use crate::{
    Practice,
    machine::{RealMachine, Whose},
};

pub const SERVICE_NAME: &str = "RoomwrightStudent";
pub const AGENT_PROGRAM: &str = "roomwright-agent.exe";
/// Which consoles may see this PC. The node writes to it as well.
pub(crate) const SETTINGS: &str = "student.toml";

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
        type Parts = (DeskHandle, Arc<dyn Machine>, Option<tokio::task::JoinHandle<()>>);
        let (desk, machine, keeper): Parts = match seat {
            Seat::MadeUp(seed) => {
                let pc = Arc::new(SimulatedPc::new(seed));
                (Desk::start(Arc::clone(&pc) as _), pc, None)
            }
            Seat::SignedInUser(practice) | Seat::ThisUser(practice) => {
                let agent = std::env::current_exe()?.with_file_name(AGENT_PROGRAM);
                if !agent.is_file() {
                    bail!("{} is missing. Install Roomwright again", agent.display());
                }
                let board = Switchboard::start();
                let desk = board.desk();
                let as_user = matches!(seat, Seat::SignedInUser(_));
                let whose = if as_user { Whose::SignedInUser } else { Whose::ThisUser };
                let keeper = keep_agent(board, agent, practice, as_user, changes.subscribe());
                let machine: Arc<dyn Machine> = match practice.careful {
                    true => Arc::new(SimulatedPc::new(1)),
                    false => Arc::new(RealMachine::new(&folder, whose)),
                };
                (desk, machine, Some(tokio::spawn(keeper)))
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
                ..Capabilities::default()
            },
            dry_run: seat.is_careful(),
        };
        let node = Node::start(config, identity, desk, machine).await?;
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

/// Keeps one agent running for whoever uses this PC.
async fn keep_agent(
    board: Switchboard,
    program: PathBuf,
    practice: Practice,
    as_user: bool,
    mut changes: watch::Receiver<u64>,
) {
    let mut arguments = Vec::new();
    if practice.careful {
        arguments.push("--practice");
    }
    if practice.test_picture {
        arguments.push("--test-picture");
    }
    let mut backoff = Backoff::default();
    loop {
        changes.mark_unchanged();
        let session = if as_user { session::in_use() } else { None };
        let user = session.and_then(session::user_of);
        if as_user && user.is_none() {
            if let Ok(Err(_)) = timeout(LOOK_AGAIN, changes.changed()).await {
                return;
            }
            continue;
        }
        let since = Instant::now();
        match session::start(&program, &arguments, user.as_ref()) {
            Ok(mut child) => {
                tracing::info!(?session, "an agent has started");
                let (Some(from), Some(to)) = (child.output.take(), child.input.take()) else {
                    return;
                };
                let end = tokio::select! {
                    () = board.serve(File::from_std(from), File::from_std(to)) => End::ByItself,
                    end = no_longer_wanted(&mut changes, session) => end,
                };
                tracing::info!(?session, ?end, "the agent is ending");
                // Waits for that on another thread. This one may be needed to tell
                // the agent.
                let _ = spawn_blocking(move || drop(child)).await;
                match end {
                    End::ByItself => {}
                    End::SomeoneElse => backoff.reset(),
                    End::Stopping => return,
                }
            }
            Err(error) => tracing::error!(%error, "the agent could not be started"),
        }
        if since.elapsed() > RAN_WELL {
            backoff.reset();
        }
        if let Ok(Err(_)) = timeout(backoff.next_delay(), changes.changed()).await {
            return;
        }
    }
}

/// Why an agent ends.
#[derive(Debug)]
enum End {
    ByItself,
    SomeoneElse,
    Stopping,
}

/// Returns once another session is in use than this one, or the service stops.
/// Without a session, only the latter counts.
async fn no_longer_wanted(changes: &mut watch::Receiver<u64>, session: Option<u32>) -> End {
    while changes.changed().await.is_ok() {
        // Between two sessions there is a moment without any.
        if session.is_some() && session::in_use().is_some_and(|now| Some(now) != session) {
            return End::SomeoneElse;
        }
    }
    End::Stopping
}

/// This PC's key. One that can't be read is never replaced, because every console
/// would then take this for a different PC.
fn identity(folder: &Path) -> anyhow::Result<Identity> {
    let file = SecretFile::new(folder.join("student.rwkey"), "student identity", Scope::Machine);
    if let Some(stored) = file.load()? {
        let private = <[u8; 32]>::try_from(stored.as_slice())
            .map(Zeroizing::new)
            .ok()
            .context("this PC's key file has the wrong length")?;
        return Ok(Identity::from_private(private)?);
    }
    let identity = Identity::generate()?;
    file.create(identity.private_bytes())?;
    Ok(identity)
}

/// Where an installed student client keeps its data. Students can't open it.
pub fn installed_folder() -> anyhow::Result<PathBuf> {
    let above = folders::program_data()?.join("Roomwright");
    let folder = above.join("Student");
    folders::keep_private(&above)?;
    folders::keep_private(&folder)?;
    Ok(folder)
}

/// Lets a console see this PC, as its enrolment file allows, and returns it. A running
/// service has to be restarted to notice.
pub fn enrol(folder: &Path, file: &Path) -> anyhow::Result<EnrolledConsole> {
    let text = read_enrolment(file)?;
    add_console(folder, EnrolmentFile::from_text(&text, jiff::Timestamp::now())?)
}

pub fn read_enrolment(file: &Path) -> anyhow::Result<Zeroizing<String>> {
    let text = std::fs::read_to_string(file)
        .with_context(|| format!("{} could not be read", file.display()))?;
    Ok(Zeroizing::new(text))
}

pub(crate) fn add_console(folder: &Path, file: EnrolmentFile) -> anyhow::Result<EnrolledConsole> {
    let console = EnrolledConsole::from(file);
    let settings_file = SettingsFile::new(folder.join(SETTINGS));
    let mut settings: StudentSettings = settings_file.load()?.value;
    settings.enrol(console.clone());
    settings_file.save(&settings)?;
    Ok(console)
}
