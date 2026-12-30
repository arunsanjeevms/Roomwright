//! The student side of Roomwright.
//!
//! [`Node`] owns the network: it admits only enrolled consoles, checks each
//! command against that console's role, and logs what was done. [`Desk`] carries
//! commands out in the signed-in user's session. The two talk through messages,
//! because on a real PC they run in different processes. What concerns the PC as a
//! whole goes to a caretaker beside the network, which works without a user. A
//! warden next to it keeps the rules, and a guard beside the desk sees that
//! programs and web pages follow them. In the same way a notekeeper writes down how the
//! PC is used, if an administrator wants that, and an observer beside the desk looks. A
//! stocktaker knows what hardware belongs to the PC and notices when some of it is gone.

mod camera;
mod caretaker;
mod desk;
mod enrolled;
mod files;
mod guard;
mod logbook;
mod node;
mod notekeeper;
mod observer;
mod player;
mod practice_folder;
mod remote;
mod rulebook;
mod scene;
mod session;
mod simulated;
mod simulated_disk;
mod simulated_parts;
mod simulated_report;
mod simulated_shell;
mod stock;
mod stocktaker;
mod streams;
mod tally;
mod terminals;
mod voice;
mod warden;

pub use camera::Cameras;
pub use caretaker::{Machine, MachineRules, ProcessCost};
pub use desk::{ConsolePort, Desk, DeskHandle, Platform, Running};
pub use enrolled::{DEFAULT_PORT, EnrolledConsole, StudentSettings};
pub use files::{Disk, SPARE_ROOM};
pub use guard::{InFront, InUse, OpenPage, OpenProgram};
pub use node::{Kind, Node, NodeConfig, NodeError};
pub use notekeeper::leave_notes;
pub use player::{AskAgain, Player, Showing};
pub use practice_folder::PracticeFolder;
pub use remote::{Switchboard, run_agent};
pub use scene::{
    CameraHere, CameraStage, Deed, Ending, EyesUp, Leaving, News, NotesShown, Password, Received,
    Refused, RulesHere, RulesShown, Scene, SessionId, SharedScreen, SoundLimit, StudentAction,
    TimeLeft, Viewer, VoiceHere, VoiceStage, Watching,
};
pub use simulated::{Pressed, SimulatedPc};
pub use simulated_disk::SimulatedDisk;
pub use simulated_parts::made_up_parts;
pub use simulated_report::made_up_report;
pub use simulated_shell::{ShellSetting, SimulatedShell};
pub use stock::Inventory;
pub use stocktaker::leave_list;
pub use terminals::CommandLine;
pub use voice::Sounds;
