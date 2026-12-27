//! Uses the real console the way a teacher does: real windows, drawn off-screen,
//! and real connections to made-up student PCs on this computer.

use std::{
    cell::RefCell,
    net::SocketAddr,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use i_slint_backend_testing::ElementHandle;
use jiff::{Timestamp, tz::TimeZone};
use roomwright_console::{
    app::{App, Mailbox, Surroundings},
    pictures::Pictures,
    ui::{DeskState, DeskView, SheetKind},
};
use rw_console::{Console, ConsoleConfig, ConsoleHandle, ConsoleSettings};
use rw_link::{EnrolmentFile, Identity, discover};
use rw_proto::{Capabilities, Role, ScreenState};
use rw_store::SettingsFile;
use rw_student::{Desk, Node, NodeConfig, SimulatedPc, StudentSettings, Watching};
use rw_ui::offscreen::{Actor, Stage};
use slint::{ComponentHandle, Model, platform::Key};
use tempfile::TempDir;
use tokio::runtime::Runtime;

const PATIENCE: Duration = Duration::from_secs(10);
const WIDTH: f32 = 1280.0;
const HEIGHT: f32 = 800.0;

struct Student {
    pc: Arc<SimulatedPc>,
    node: Node,
    folder: TempDir,
}

impl Student {
    fn watching(&self) -> Watching {
        self.pc.watching()
    }
}

/// A teacher sitting in front of the console.
struct Teacher {
    stage: Stage,
    app: Rc<App>,
    console: Console,
    runtime: Runtime,
    folder: TempDir,
    /// Where the "save file" dialog says to save.
    save_as: Rc<RefCell<Option<PathBuf>>>,
    search_targets: Rc<RefCell<Vec<SocketAddr>>>,
}
