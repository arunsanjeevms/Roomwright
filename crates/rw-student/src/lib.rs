//! The student side of Roomwright.
//!
//! [`Node`] owns the network: it admits only enrolled consoles, checks each
//! command against that console's role, and logs what was done. [`Desk`] carries
//! commands out in the signed-in user's session. The two talk through messages,
//! because on a real PC they run in different processes. What concerns the PC as a
//! whole goes to a caretaker beside the network, which works without a user.

mod caretaker;
mod desk;
mod enrolled;
mod files;
mod node;
mod player;
mod remote;
mod scene;
mod session;
mod simulated;
mod simulated_disk;
mod simulated_shell;
mod streams;
mod terminals;

pub use caretaker::Machine;
pub use desk::{ConsolePort, Desk, DeskHandle, Platform, Running};
pub use enrolled::{DEFAULT_PORT, EnrolledConsole, StudentSettings};
pub use files::{Disk, SPARE_ROOM};
pub use node::{Node, NodeConfig, NodeError};
pub use player::{AskAgain, Player, Showing};
pub use remote::{Switchboard, run_agent};
pub use scene::{
    Deed, EyesUp, Leaving, News, Received, Scene, SessionId, SharedScreen, SoundLimit,
    StudentAction, Viewer, Watching,
};
pub use simulated::{Pressed, SimulatedPc};
pub use simulated_disk::SimulatedDisk;
pub use simulated_shell::{ShellSetting, SimulatedShell};
pub use terminals::CommandLine;
