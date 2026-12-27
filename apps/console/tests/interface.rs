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

    /// With this many students, already connected and on the board.
    fn with_class(size: u32) -> (Self, Vec<Student>) {
        let teacher = Self::new();
        let students: Vec<Student> = (1..=size).map(|seed| teacher.enrol(seed)).collect();
        let handle = teacher.handle();
        for student in &students {
            let address = student.node.address().to_string();
            teacher.runtime.block_on(handle.add_by_address(address)).unwrap();
        }
        teacher.until("everyone's screen is on the board", || {
            teacher.desks().len() == students.len()
                && teacher.desks().iter().all(|desk| desk.state == DeskState::Live)
        });
        (teacher, students)
    }

    fn handle(&self) -> ConsoleHandle {
        self.console.handle()
    }

    /// Starts a student PC that has this console's enrolment file.
    fn enrol(&self, seed: u32) -> Student {
        self.start_student(seed, self.handle().create_enrolment(Role::Teacher, 1, vec![]).unwrap())
    }

    fn start_student(&self, seed: u32, file: EnrolmentFile) -> Student {
        let folder = TempDir::new().unwrap();
        SettingsFile::new(folder.path().join("student.toml"))
            .save(&StudentSettings { consoles: vec![file.into()], ..StudentSettings::default() })
            .unwrap();
        let pc = Arc::new(SimulatedPc::new(seed));
        let config = NodeConfig {
            name: format!("LAB-{seed:02}"),
            folder: folder.path().into(),
            listen: Some(SocketAddr::from(([127, 0, 0, 1], 0))),
            media: Capabilities::default(),
            dry_run: true,
        };
        let _runtime = self.runtime.enter();
        let desk = Desk::start(pc.clone());
        let identity = Identity::generate().unwrap();
        let node = self.runtime.block_on(Node::start(config, identity, desk)).unwrap();
        Student { pc, node, folder }
    }

    /// Lets the program run for a moment.
    fn breathe(&self) {
        self.app.pump();
        self.stage.wait(Duration::from_millis(30));
    }

    fn until(&self, what: &str, check: impl Fn() -> bool) {
        let end = Instant::now() + PATIENCE;
        loop {
            self.breathe();
            if check() {
                return;
            }
            assert!(Instant::now() < end, "gave up waiting until {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn main(&self) -> Actor<'_, roomwright_console::ui::MainWindow> {
        self.stage.on(self.app.window())
    }

    fn click(&self, name: &str) {
        let (x, y) = centre(self.app.window(), name);
        self.main().click(x, y);
        self.breathe();
    }

    /// Replaces what is in a text field.
    fn fill(&self, name: &str, text: &str) {
        self.click(name);
        self.main().holding(Key::Control, |actor| actor.key("a"));
        self.main().key(Key::Delete);
        self.main().type_text(text);
    }

    fn sees(&self, name: &str) -> bool {
        // Drawing makes the window build whatever has just appeared.
        self.main().picture().unwrap();
        ElementHandle::find_by_accessible_label(self.app.window(), name).next().is_some()
    }

    fn desks(&self) -> Vec<DeskView> {
        self.app.window().get_desks().iter().collect()
    }

    fn names(&self) -> Vec<String> {
        self.desks().into_iter().map(|desk| desk.name.into()).collect()
    }

    fn chosen(&self) -> Vec<String> {
        let chosen = self.desks().into_iter().filter(|desk| desk.selected);
        chosen.map(|desk| desk.name.into()).collect()
    }

    fn sheet(&self) -> SheetKind {
        self.app.window().get_sheet()
    }

    fn close(self) {
        let Self { app, console, runtime, .. } = self;
        drop(app);
        let began = Instant::now();
        runtime.block_on(console.stop());
        assert!(began.elapsed() < Duration::from_secs(4), "something kept the console running");
    }
}
