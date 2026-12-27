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

impl Teacher {
    fn new() -> Self {
        let folder = TempDir::new().unwrap();
        SettingsFile::new(folder.path().join("console.toml"))
            .save(&ConsoleSettings {
                display_name: "Ms Okonkwo".into(),
                ..ConsoleSettings::default()
            })
            .unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let stage = Stage::set_up().unwrap();
        let mailbox = Mailbox::new(|| ());
        let pictures = Pictures::start(mailbox.signals()).unwrap();
        let config = ConsoleConfig { folder: folder.path().into(), listen: None };
        let starting = Console::start(config, Identity::generate().unwrap(), pictures.handler());
        let (console, events) = runtime.block_on(starting).unwrap();

        let save_as = Rc::<RefCell<Option<PathBuf>>>::default();
        let search_targets = Rc::<RefCell<Vec<SocketAddr>>>::default();
        let around = Surroundings {
            ask_where: Box::new({
                let save_as = Rc::clone(&save_as);
                move |_suggested, done| done(save_as.borrow().clone())
            }),
            search_targets: Box::new({
                let targets = Rc::clone(&search_targets);
                move || targets.borrow().clone()
            }),
            own_addresses: Box::new(|| vec!["127.0.0.1".into()]),
            picture_folder: folder.path().join("Pictures"),
            zone: TimeZone::UTC,
        };
        let handle = runtime.handle().clone();
        let app = App::start(console.handle(), events, pictures, mailbox, around, handle).unwrap();
        stage.show(app.window(), WIDTH, HEIGHT, 1.0).unwrap();
        Self { stage, app, console, runtime, folder, save_as, search_targets }
    }
}
