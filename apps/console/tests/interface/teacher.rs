//! A teacher in front of a console that is drawn off-screen, and students on
//! made-up PCs.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    net::SocketAddr,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use i_slint_backend_testing::ElementHandle;
use jiff::tz::TimeZone;
use roomwright_console::{
    app::{App, Mailbox, NewFile, OpenPractice, Surroundings},
    files::Wanted,
    pictures::{CLOSE_UP, Pictures},
    profiles::{FIRST, Profiles},
    storage::SecretFor,
    teachers::SignedIn,
    ui::{DeskState, DeskView, LookWindow, MainWindow, SheetKind},
};
use rw_console::{
    Console, ConsoleConfig, ConsoleHandle, ConsoleSettings, KeptSecret, KnownPc, MediaHandler,
    Sound,
};
use rw_link::{EnrolmentFile, Identity};
use rw_media::voice::{Listener, Tone, pitch};
use rw_proto::{
    Capabilities, Command, InputEvent, MediaPacket, MediaPayload, Part, PublicKey, Role,
    TalkCommand,
};
use rw_store::SettingsFile;
use rw_student::{
    Desk, DeskHandle, Kind, Node, NodeConfig, Pressed, Received, SimulatedPc, StudentSettings,
    Watching,
};
use rw_ui::offscreen::{Actor, Stage};
use slint::{ComponentHandle, Model, platform::Key};
use tempfile::TempDir;
use tokio::runtime::Runtime;

use crate::own_screen::{MadeUpScreen, Seen};

pub const PATIENCE: Duration = Duration::from_secs(10);
pub const WIDTH: f32 = 1280.0;
pub const HEIGHT: f32 = 800.0;

pub struct Student {
    pub pc: Arc<SimulatedPc>,
    pub desk: DeskHandle,
    pub node: Node,
    pub folder: TempDir,
    seed: u32,
    private: [u8; 32],
}

/// A student PC that is switched off.
pub struct Off {
    folder: TempDir,
    seed: u32,
    private: [u8; 32],
    port: u16,
}

impl Student {
    pub fn key(&self) -> PublicKey {
        self.node.public_key()
    }

    pub fn watching(&self) -> Watching {
        self.pc.watching()
    }

    pub fn letters(&self) -> Vec<Received> {
        self.pc.scene().letters
    }

    pub fn eyes_up(&self) -> Option<String> {
        self.pc.scene().eyes_up.map(|cover| cover.text)
    }

    /// What the teacher's mouse and keyboard did here.
    pub fn input(&self) -> Vec<InputEvent> {
        let input = |pressed| match pressed {
            Pressed::Input(event, _) => Some(event),
            Pressed::Keys(_) => None,
        };
        self.pc.pressed().into_iter().filter_map(input).collect()
    }
}

/// A teacher sitting in front of the console.
pub struct Teacher {
    pub stage: Stage,
    pub app: Rc<App>,
    pub console: Console,
    pub runtime: Runtime,
    pub folder: TempDir,
    /// Where the "save file" dialog says to save.
    pub save_as: Rc<RefCell<Option<PathBuf>>>,
    /// What that dialog was opened for last.
    pub last_new_file: Rc<Cell<Option<NewFile>>>,
    /// What gets picked in the dialogs for files and folders, and which were opened.
    pub picks: Rc<RefCell<Vec<PathBuf>>>,
    pub asked_for: Rc<RefCell<Vec<Wanted>>>,
    /// Folders that Windows was asked to show.
    pub shown_folders: Rc<RefCell<Vec<PathBuf>>>,
    pub search_targets: Rc<RefCell<Vec<SocketAddr>>>,
    pub practice_opened: Rc<Cell<u32>>,
    pub guide_opened: Rc<Cell<u32>>,
    /// What is on the teacher's own clipboard.
    pub clipboard: Rc<RefCell<String>>,
    /// How often a window that was open already came to the front.
    pub raised: Rc<Cell<u32>>,
    /// Where pictures come in from the network, and the last close-up that did.
    pub media: MediaHandler,
    pub last_close_up: LastPicture,
    /// What happened to the teacher's own screen.
    pub screen: Seen,
    /// How often a password for recordings was kept.
    pub kept_keys: Rc<Cell<u32>>,
    /// Passwords for the storage and for events, as they were kept last.
    pub kept_secrets: KeptSecrets,
    /// How often the alarm has sounded.
    pub alarms: Rc<Cell<u32>>,
    /// How high the voice is that comes out of the teacher's loudspeakers.
    pub heard: Arc<Mutex<Option<u32>>>,
    /// How many bytes are free where recordings go.
    pub free_space: Arc<AtomicU64>,
}

pub type KeptSecrets = Rc<RefCell<HashMap<SecretFor, KeptSecret>>>;
pub type LastPicture = Arc<Mutex<Option<(PublicKey, u64, MediaPacket)>>>;

impl Teacher {
    pub fn new() -> Self {
        Self::open(Vec::new(), false)
    }

    /// With PCs from an earlier lesson, or in the practice class.
    pub fn open(pcs: Vec<KnownPc>, practice: bool) -> Self {
        let folder = TempDir::new().unwrap();
        SettingsFile::new(folder.path().join("console.toml"))
            .save(&ConsoleSettings {
                display_name: "Ms Okonkwo".into(),
                pcs,
                ..ConsoleSettings::default()
            })
            .unwrap();
        Self::open_in(folder, practice)
    }

    /// With all that an earlier lesson has left in this folder.
    pub fn open_in(folder: TempDir, practice: bool) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let stage = Stage::set_up().unwrap();
        let mailbox = Mailbox::new(|| ());
        let pictures = Pictures::start(mailbox.signals()).unwrap();
        let free_space = Arc::new(AtomicU64::new(u64::MAX));
        let free = Arc::clone(&free_space);
        let heard = Arc::<Mutex<Option<u32>>>::default();
        let config = ConsoleConfig {
            zone: TimeZone::UTC,
            sound: made_up_sound(&heard),
            room: Arc::new(move |_| Some(free.load(Ordering::Relaxed))),
            ..ConsoleConfig::new(folder.path().into())
        };
        let last_close_up = LastPicture::default();
        let media: MediaHandler = Arc::new({
            let (last, show) = (Arc::clone(&last_close_up), pictures.handler());
            move |pc, connection, packet: MediaPacket| {
                let is_whole = matches!(packet.payload, MediaPayload::Picture(_));
                if packet.stream == CLOSE_UP && is_whole {
                    *last.lock().unwrap() = Some((pc, connection, packet.clone()));
                }
                show(pc, connection, packet);
            }
        });
        let profiles = Profiles::new(folder.path());
        let identity = profiles.open(FIRST, "").unwrap();
        let own = Identity::from_private((*identity.private_bytes()).into()).unwrap();
        let signed_in = SignedIn { profiles, id: FIRST, identity: Arc::new(own) };
        let starting = Console::start(config, identity, Arc::clone(&media));
        let (console, events) = runtime.block_on(starting).unwrap();

        let save_as = Rc::<RefCell<Option<PathBuf>>>::default();
        let last_new_file = Rc::<Cell<Option<NewFile>>>::default();
        let picks = Rc::<RefCell<Vec<PathBuf>>>::default();
        let asked_for = Rc::<RefCell<Vec<Wanted>>>::default();
        let shown_folders = Rc::<RefCell<Vec<PathBuf>>>::default();
        let search_targets = Rc::<RefCell<Vec<SocketAddr>>>::default();
        let practice_opened = Rc::<Cell<u32>>::default();
        let guide_opened = Rc::<Cell<u32>>::default();
        let clipboard = Rc::<RefCell<String>>::default();
        let raised = Rc::<Cell<u32>>::default();
        let screen = Seen::default();
        let kept_keys = Rc::<Cell<u32>>::default();
        let kept_secrets = KeptSecrets::default();
        let alarms = Rc::<Cell<u32>>::default();
        let around = Surroundings {
            place_window: Box::new(|_, _, _| ()),
            raise: Box::new({
                let raised = Rc::clone(&raised);
                move |_| raised.set(raised.get() + 1)
            }),
            ask_where: Box::new({
                let (save_as, last) = (Rc::clone(&save_as), Rc::clone(&last_new_file));
                move |what, _suggested, done| {
                    last.set(Some(what));
                    done(save_as.borrow().clone());
                }
            }),
            ask_which: Box::new({
                let (picks, asked_for) = (Rc::clone(&picks), Rc::clone(&asked_for));
                move |wanted, done| {
                    asked_for.borrow_mut().push(wanted);
                    done(picks.borrow().clone());
                }
            }),
            search_targets: Box::new({
                let targets = Rc::clone(&search_targets);
                move || targets.borrow().clone()
            }),
            own_addresses: Box::new(|| vec!["127.0.0.1".into()]),
            picture_folder: folder.path().join("Pictures"),
            documents: folder.path().join("Documents"),
            show_folder: Box::new({
                let shown = Rc::clone(&shown_folders);
                move |folder: &Path| {
                    shown.borrow_mut().push(folder.to_owned());
                    Ok(())
                }
            }),
            copy: Box::new({
                let clipboard = Rc::clone(&clipboard);
                move |text| {
                    text.clone_into(&mut clipboard.borrow_mut());
                    Ok(())
                }
            }),
            paste: Box::new({
                let clipboard = Rc::clone(&clipboard);
                move || Ok(clipboard.borrow().clone())
            }),
            screen: Box::new(MadeUpScreen { seen: screen.clone(), strip_on: RefCell::default() }),
            keep_key: Box::new({
                let kept = Rc::clone(&kept_keys);
                move |_| {
                    kept.set(kept.get() + 1);
                    Ok(())
                }
            }),
            keep_secret: Box::new({
                let kept = Rc::clone(&kept_secrets);
                move |what, secret| {
                    kept.borrow_mut().insert(what, secret.clone());
                    Ok(())
                }
            }),
            plays_video: Box::new(|| true),
            sound_alarm: Box::new({
                let alarms = Rc::clone(&alarms);
                move || alarms.set(alarms.get() + 1)
            }),
            teacher: (!practice).then_some(signed_in),
            open_guide: Box::new({
                let opened = Rc::clone(&guide_opened);
                move || {
                    opened.set(opened.get() + 1);
                    Ok(())
                }
            }),
            open_practice: (!practice).then(|| -> OpenPractice {
                let opened = Rc::clone(&practice_opened);
                Box::new(move || {
                    opened.set(opened.get() + 1);
                    Ok(())
                })
            }),
            zone: TimeZone::UTC,
        };
        let handle = runtime.handle().clone();
        let app = App::start(console.handle(), events, pictures, mailbox, around, handle).unwrap();
        stage.show(app.window(), WIDTH, HEIGHT, 1.0).unwrap();
        Self {
            stage,
            app,
            console,
            runtime,
            folder,
            save_as,
            last_new_file,
            picks,
            asked_for,
            shown_folders,
            search_targets,
            practice_opened,
            guide_opened,
            clipboard,
            raised,
            media,
            last_close_up,
            screen,
            kept_keys,
            kept_secrets,
            alarms,
            heard,
            free_space,
        }
    }

    /// With this many students, already connected and on the board.
    pub fn with_class(size: u32) -> (Self, Vec<Student>) {
        Self::with_class_as(Role::Teacher, size)
    }

    /// The same, with more or fewer rights.
    pub fn with_class_as(role: Role, size: u32) -> (Self, Vec<Student>) {
        Self::with_class_from(role, size, |_| ())
    }

    /// With something else in the enrolment files.
    pub fn with_class_from(
        role: Role,
        size: u32,
        change: impl Fn(&mut EnrolmentFile),
    ) -> (Self, Vec<Student>) {
        let teacher = Self::new();
        let enrol = |seed| {
            let mut file = teacher.handle().create_enrolment(role, 1, vec![]).unwrap();
            change(&mut file);
            teacher.start_student(seed, file)
        };
        let students: Vec<Student> = (1..=size).map(enrol).collect();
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

    pub fn handle(&self) -> ConsoleHandle {
        self.console.handle()
    }

    /// Starts a student PC that has this console's enrolment file.
    pub fn enrol(&self, seed: u32) -> Student {
        self.start_student(seed, self.handle().create_enrolment(Role::Teacher, 1, vec![]).unwrap())
    }

    pub fn start_student(&self, seed: u32, file: EnrolmentFile) -> Student {
        self.start_shared_student(seed, vec![file])
    }

    /// One whom several teachers look after.
    pub fn start_shared_student(&self, seed: u32, files: Vec<EnrolmentFile>) -> Student {
        let folder = TempDir::new().unwrap();
        let consoles = files.into_iter().map(Into::into).collect();
        SettingsFile::new(folder.path().join("student.toml"))
            .save(&StudentSettings { consoles, ..StudentSettings::default() })
            .unwrap();
        let pc = Arc::new(SimulatedPc::new(seed));
        self.open_student(folder, pc, seed, Identity::generate().unwrap(), 0)
    }

    pub fn switch_off(&self, student: Student) -> Off {
        let Student { node, folder, seed, private, .. } = student;
        let port = node.address().port();
        self.runtime.block_on(node.stop());
        Off { folder, seed, private, port }
    }

    /// It comes back with the same key and at the same address, and the console knows.
    pub fn switch_on(&self, off: Off) -> Student {
        self.switch_on_without(off, |_| false)
    }

    /// Somebody has opened it in the meantime.
    pub fn switch_on_without(&self, off: Off, taken: impl Fn(&Part) -> bool) -> Student {
        let identity = Identity::from_private(off.private.into()).unwrap();
        let pc = Arc::new(SimulatedPc::new(off.seed));
        pc.take_away(taken);
        let student = self.open_student(off.folder, pc, off.seed, identity, off.port);
        self.handle().reconnect();
        student
    }

    fn open_student(
        &self,
        folder: TempDir,
        pc: Arc<SimulatedPc>,
        seed: u32,
        identity: Identity,
        port: u16,
    ) -> Student {
        let config = NodeConfig {
            name: format!("LAB-{seed:02}"),
            folder: folder.path().into(),
            listen: Some(SocketAddr::from(([127, 0, 0, 1], port))),
            media: Capabilities::default(),
            dry_run: true,
            kind: Kind::Pc,
        };
        let _runtime = self.runtime.enter();
        let desk = Desk::start(pc.clone());
        let private = *identity.private_bytes();
        let starting = Node::start(config, identity, desk.clone(), pc.clone());
        let node = self.runtime.block_on(starting).unwrap();
        Student { pc, desk, node, folder, seed, private }
    }

    /// Lets the program run for a moment.
    pub fn breathe(&self) {
        self.app.pump();
        self.stage.wait(Duration::from_millis(30));
    }

    pub fn until(&self, what: &str, check: impl Fn() -> bool) {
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

    /// Waits until the PCs have answered whatever they were asked to do so far.
    pub fn hear_from(&self, students: &[Student]) {
        for student in students {
            let harmless = Command::Talk(TalkCommand::LowerHand);
            let answer = self.handle().request(&student.node.public_key(), harmless);
            self.runtime.block_on(answer).unwrap();
        }
    }

    pub fn main(&self) -> Actor<'_, MainWindow> {
        self.stage.on(self.app.window())
    }

    pub fn click(&self, name: &str) {
        let (x, y) = centre(self.app.window(), name);
        self.main().click(x, y);
        self.breathe();
    }

    /// Opens a list and takes one of its options, counted from the top.
    pub fn pick(&self, list: &str, option: u8) {
        let (x, y) = centre(self.app.window(), list);
        self.main().click(x, y);
        // The list opens just below. Each option is 32 pixels high.
        self.main().click(x, y + 17.0 + 8.0 + 32.0 * (f32::from(option) + 0.5));
        self.breathe();
    }

    /// Replaces what is in a text field.
    pub fn fill(&self, name: &str, text: &str) {
        self.click(name);
        self.main().holding(Key::Control, |actor| actor.key("a"));
        self.main().key(Key::Delete);
        self.main().type_text(text);
    }

    pub fn sees(&self, name: &str) -> bool {
        // Drawing makes the window build whatever has just appeared.
        self.main().picture().unwrap();
        ElementHandle::find_by_accessible_label(self.app.window(), name).next().is_some()
    }

    pub fn desks(&self) -> Vec<DeskView> {
        self.app.window().get_desks().iter().collect()
    }

    pub fn names(&self) -> Vec<String> {
        self.desks().into_iter().map(|desk| desk.name.into()).collect()
    }

    pub fn chosen(&self) -> Vec<String> {
        let chosen = self.desks().into_iter().filter(|desk| desk.selected);
        chosen.map(|desk| desk.name.into()).collect()
    }

    /// What the side panel says about the chosen PC.
    pub fn fact(&self, label: &str) -> Option<String> {
        let facts = self.app.window().get_selection().facts;
        facts.iter().find(|fact| fact.label == label).map(|fact| fact.value.into())
    }

    pub fn sheet(&self) -> SheetKind {
        self.app.window().get_sheet()
    }

    pub fn with_control(&self, key: &str) {
        self.main().holding(Key::Control, |actor| actor.key(key));
        self.breathe();
    }

    pub fn with_control_and_shift(&self, key: &str) {
        let main = self.main();
        main.holding(Key::Control, |_| main.holding(Key::Shift, |actor| actor.key(key)));
        self.breathe();
    }

    pub fn toast(&self) -> String {
        self.app.window().get_toast().into()
    }

    /// What the "Sent" list says about each message and question.
    pub fn sent(&self) -> Vec<String> {
        self.app.window().get_sent_list().iter().map(|sent| sent.note.into()).collect()
    }

    /// Opens the close-up window for a student and waits for the picture.
    pub fn look_at(&self, name: &str) -> LookWindow {
        self.click(name);
        self.click("Look at this screen");
        let look = self.app.look_window().unwrap();
        self.stage.show(&look, 1120.0, 760.0, 1.0).unwrap();
        self.until("the picture arrives", || look.get_state() == DeskState::Live);
        look
    }

    pub fn close(self) {
        let Self { app, console, runtime, .. } = self;
        drop(app);
        let began = Instant::now();
        runtime.block_on(console.stop());
        assert!(began.elapsed() < Duration::from_secs(4), "something kept the console running");
    }
}

/// The teacher speaks at 700 Hz, and nothing is played.
fn made_up_sound(heard: &Arc<Mutex<Option<u32>>>) -> Sound {
    let heard = Arc::clone(heard);
    Sound {
        microphone: Arc::new(|| Ok(Box::new(Tone::new(700)))),
        speaker: Arc::new(move || {
            let heard = Arc::clone(&heard);
            Ok(Box::new(Listener::new(|| 55, move |moment| *heard.lock().unwrap() = pitch(moment))))
        }),
    }
}

pub fn centre(window: &impl ComponentHandle, name: &str) -> (f32, f32) {
    window.window().take_snapshot().unwrap();
    // The last one is on top.
    let found = ElementHandle::find_by_accessible_label(window, name).last();
    let element = found.unwrap_or_else(|| panic!("there is no {name:?}"));
    assert_ne!(element.accessible_enabled(), Some(false), "{name:?} is switched off");
    let (at, size) = (element.absolute_position(), element.size());
    (at.x + size.width / 2.0, at.y + size.height / 2.0)
}
