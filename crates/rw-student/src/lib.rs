//! The student side of Roomwright.
//!
//! [`Node`] owns the network: it admits only enrolled consoles, checks each
//! command against that console's role, and logs what was done. [`Desk`] carries
//! commands out in the signed-in user's session. The two talk through messages,
//! because on a real PC they run in different processes.

mod desk;
mod enrolled;
mod node;
mod player;
mod remote;
mod scene;
mod session;
mod simulated;
mod streams;

pub use desk::{ConsolePort, Desk, DeskHandle, Platform, Running};
pub use enrolled::{DEFAULT_PORT, EnrolledConsole, StudentSettings};
pub use node::{Node, NodeConfig, NodeError};
pub use player::{AskAgain, Player, Showing};
pub use remote::{Switchboard, run_agent};
pub use scene::{
    EyesUp, Received, Scene, SessionId, SharedScreen, StudentAction, Viewer, Watching,
};
pub use simulated::{Pressed, SimulatedPc};
