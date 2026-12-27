//! Uses the real console the way a teacher does: real windows, drawn off-screen,
//! and real connections to made-up student PCs on this computer.

use std::{
    cell::{Cell, RefCell},
    net::SocketAddr,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use i_slint_backend_testing::ElementHandle;
use jiff::{Timestamp, tz::TimeZone};
use roomwright_console::{
    app::{App, Mailbox, OpenPractice, Surroundings},
    pictures::{CLOSE_UP, Pictures},
    ui::{DeskState, DeskView, LookWindow, SheetKind},
};
use rw_console::{
    Console, ConsoleConfig, ConsoleHandle, ConsoleSettings, KnownPc, MediaHandler, Place,
    WindowPlace,
};
use rw_link::{EnrolmentFile, Identity, discover};
use rw_proto::{
    Answer, Capabilities, InputEvent, KeyStep, MediaPacket, MediaPayload, Modifiers, PointerButton,
    PublicKey, Role, ScreenState,
};
use rw_store::SettingsFile;
use rw_student::{
    Desk, DeskHandle, Node, NodeConfig, Platform, Pressed, Received, SimulatedPc, StudentAction,
    StudentSettings, Watching,
};
use rw_ui::offscreen::{Actor, Stage};
use slint::{
    ComponentHandle, Model,
    platform::{Key, WindowEvent},
};
use tempfile::TempDir;
use tokio::runtime::Runtime;

const PATIENCE: Duration = Duration::from_secs(10);
const WIDTH: f32 = 1280.0;
const HEIGHT: f32 = 800.0;

struct Student {
    pc: Arc<SimulatedPc>,
    desk: DeskHandle,
    node: Node,
    folder: TempDir,
}

impl Student {
    fn watching(&self) -> Watching {
        self.pc.watching()
    }

    fn letters(&self) -> Vec<Received> {
        self.pc.scene().letters
    }

    fn eyes_up(&self) -> Option<String> {
        self.pc.scene().eyes_up.map(|cover| cover.text)
    }

    /// What the teacher's mouse and keyboard did here.
    fn input(&self) -> Vec<InputEvent> {
        let input = |pressed| match pressed {
            Pressed::Input(event, _) => Some(event),
            Pressed::Keys(_) => None,
        };
        self.pc.pressed().into_iter().filter_map(input).collect()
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
    practice_opened: Rc<Cell<u32>>,
    /// What is on the teacher's own clipboard.
    clipboard: Rc<RefCell<String>>,
    /// Where pictures come in from the network, and the last close-up that did.
    media: MediaHandler,
    last_close_up: LastPicture,
}

type LastPicture = Arc<Mutex<Option<(PublicKey, u64, MediaPacket)>>>;

impl Teacher {
    fn new() -> Self {
        Self::open(Vec::new(), false)
    }

    /// With PCs from an earlier lesson, or in the practice class.
    fn open(pcs: Vec<KnownPc>, practice: bool) -> Self {
        let folder = TempDir::new().unwrap();
        SettingsFile::new(folder.path().join("console.toml"))
            .save(&ConsoleSettings {
                display_name: "Ms Okonkwo".into(),
                pcs,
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
        let identity = Identity::generate().unwrap();
        let starting = Console::start(config, identity, Arc::clone(&media));
        let (console, events) = runtime.block_on(starting).unwrap();

        let save_as = Rc::<RefCell<Option<PathBuf>>>::default();
        let search_targets = Rc::<RefCell<Vec<SocketAddr>>>::default();
        let practice_opened = Rc::<Cell<u32>>::default();
        let clipboard = Rc::<RefCell<String>>::default();
        let around = Surroundings {
            place_window: Box::new(|_, _, _| ()),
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
            search_targets,
            practice_opened,
            clipboard,
            media,
            last_close_up,
        }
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
        let node = self.runtime.block_on(Node::start(config, identity, desk.clone())).unwrap();
        Student { pc, desk, node, folder }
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

    /// Opens a list and takes one of its options, counted from the top.
    fn pick(&self, list: &str, option: u8) {
        let (x, y) = centre(self.app.window(), list);
        self.main().click(x, y);
        // The list opens just below. Each option is 32 pixels high.
        self.main().click(x, y + 17.0 + 8.0 + 32.0 * (f32::from(option) + 0.5));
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

    fn with_control(&self, key: &str) {
        self.main().holding(Key::Control, |actor| actor.key(key));
        self.breathe();
    }

    fn toast(&self) -> String {
        self.app.window().get_toast().into()
    }

    /// What the "Sent" list says about each message and question.
    fn sent(&self) -> Vec<String> {
        self.app.window().get_sent_list().iter().map(|sent| sent.note.into()).collect()
    }

    /// Opens the close-up window for a student and waits for the picture.
    fn look_at(&self, name: &str) -> LookWindow {
        self.click(name);
        self.click("Look at this screen");
        let look = self.app.look_window().unwrap();
        self.stage.show(&look, 1120.0, 760.0, 1.0).unwrap();
        self.until("the picture arrives", || look.get_state() == DeskState::Live);
        look
    }

    fn close(self) {
        let Self { app, console, runtime, .. } = self;
        drop(app);
        let began = Instant::now();
        runtime.block_on(console.stop());
        assert!(began.elapsed() < Duration::from_secs(4), "something kept the console running");
    }
}

fn centre(window: &impl ComponentHandle, name: &str) -> (f32, f32) {
    window.window().take_snapshot().unwrap();
    // The last one is on top.
    let found = ElementHandle::find_by_accessible_label(window, name).last();
    let element = found.unwrap_or_else(|| panic!("there is no {name:?}"));
    assert_ne!(element.accessible_enabled(), Some(false), "{name:?} is switched off");
    let (at, size) = (element.absolute_position(), element.size());
    (at.x + size.width / 2.0, at.y + size.height / 2.0)
}

#[test]
fn a_pc_is_added_by_its_address_and_then_appears() {
    let teacher = Teacher::new();
    let student = teacher.enrol(1);
    assert!(teacher.sees("Add student PCs"), "an empty room says what to do");

    teacher.click("Add PCs");
    assert_eq!(teacher.sheet(), SheetKind::AddPcs);
    teacher.fill("PC name or address", "127.0.0.1:9");
    teacher.click("Add");
    let window = teacher.app.window();
    teacher.until("the problem is explained", || !window.get_problem().is_empty());
    assert!(window.get_problem().contains("127.0.0.1:9 could not be added"));

    teacher.fill("PC name or address", &student.node.address().to_string());
    teacher.main().key(Key::Return);
    teacher.until("the PC appears", || teacher.names() == ["LAB-01"]);
    teacher.until("the toast appears", || window.get_toast() == "LAB-01 has joined");
    assert_eq!(window.get_problem(), "");
    teacher.main().key(Key::Escape);
    assert_eq!(teacher.sheet(), SheetKind::None);

    teacher.until("the screen shows", || teacher.desks()[0].state == DeskState::Live);
    assert!(teacher.desks()[0].picture.size().width >= 200);
    teacher.until("the student is told", || student.watching().on_wall == ["Ms Okonkwo"]);
    teacher.close();
}

#[test]
fn an_enrolment_file_lets_a_pc_join_by_itself() {
    let teacher = Teacher::new();
    // First allow PCs to connect.
    teacher.main().holding(Key::Control, |actor| actor.key(","));
    assert_eq!(teacher.sheet(), SheetKind::Settings);
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    teacher.click("Let student PCs connect to this console");
    teacher.fill("Port", &port.to_string());
    teacher.click("Save");
    assert_eq!(teacher.sheet(), SheetKind::None, "{}", teacher.app.window().get_problem());

    let path = teacher.folder.path().join("hill road.rwenrol");
    *teacher.save_as.borrow_mut() = Some(path.clone());
    teacher.click("Add PCs");
    teacher.click("Save file…");
    let window = teacher.app.window();
    teacher.until("the file is saved", || !window.get_saved_to().is_empty());
    let text = std::fs::read_to_string(path).unwrap();
    let file = EnrolmentFile::from_text(&text, Timestamp::now()).unwrap();
    let student = teacher.start_student(5, file);
    teacher.until("the PC joins", || teacher.names() == ["LAB-05"]);
    teacher.until("the student is told", || student.watching().connected == ["Ms Okonkwo"]);
    teacher.close();
}

#[test]
fn searching_finds_enrolled_pcs() {
    let teacher = Teacher::new();
    let student = teacher.enrol(3);
    let socket = teacher.runtime.block_on(tokio::net::UdpSocket::bind("127.0.0.1:0")).unwrap();
    teacher.search_targets.borrow_mut().push(socket.local_addr().unwrap());
    let console = teacher.handle().public_key();
    let port = student.node.address().port();
    teacher
        .runtime
        .spawn(discover::answer(socket, "LAB-03".into(), port, move |key| *key == console));

    teacher.click("Add PCs");
    teacher.click("Search the network");
    let window = teacher.app.window();
    teacher.until("the PC is found", || window.get_found().row_count() == 1);
    let found = window.get_found().row_data(0).unwrap();
    assert_eq!(found.name, "LAB-03");
    // The last "Add" button belongs to the PC that was found.
    teacher.click("Add");
    teacher.until("the PC joins", || teacher.names() == ["LAB-03"]);
    teacher.until("it leaves the list", || window.get_found().row_count() == 0);
    teacher.close();
}

#[test]
fn looking_closely_is_live_and_the_student_can_tell() {
    let (teacher, students) = Teacher::with_class(2);
    let (x, y) = centre(teacher.app.window(), "LAB-01");
    teacher.main().double_click(x, y);
    teacher.until("the window opens", || teacher.app.look_window().is_some());
    let look = teacher.app.look_window().unwrap();
    teacher.stage.show(&look, 1120.0, 760.0, 1.0).unwrap();
    teacher.until("the picture arrives", || look.get_state() == DeskState::Live);
    assert_eq!(look.get_picture().size().width, 1280);
    assert_eq!(look.get_student(), "LAB-01");
    teacher.until("the student is told", || students[0].watching().close_up == ["Ms Okonkwo"]);
    assert!(students[1].watching().close_up.is_empty());

    let actor = teacher.stage.on(&look);
    let (x, y) = centre(&look, "Next student");
    actor.click(x, y);
    teacher.until("the other student shows", || {
        look.get_student() == "LAB-02" && look.get_state() == DeskState::Live
    });
    teacher.until("both students are told", || {
        students[0].watching().close_up.is_empty()
            && students[1].watching().close_up == ["Ms Okonkwo"]
    });
    assert!(!look.get_has_next() && look.get_has_previous());

    let (x, y) = centre(&look, "Save a picture");
    actor.click(x, y);
    let saved = teacher.folder.path().join("Pictures");
    teacher.until("the picture is saved", || {
        std::fs::read_dir(&saved).is_ok_and(|mut files| files.next().is_some())
    });

    look.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
    teacher.until("nobody is watched closely", || students[1].watching().close_up.is_empty());
    assert!(teacher.app.look_window().is_none());

    // The same window opens again, for whoever is chosen now.
    teacher.main().key(Key::Return);
    teacher.until("the student is told again", || {
        students.iter().any(|student| !student.watching().close_up.is_empty())
    });
    drop(look);
    teacher.close();
}

#[test]
fn eyes_up_and_the_lock_reach_whoever_is_chosen() {
    let (teacher, students) = Teacher::with_class(3);
    let window = teacher.app.window();
    let locked = || students.iter().map(|student| student.pc.is_locked()).collect::<Vec<_>>();
    assert_eq!(window.get_attention(), "");
    assert_eq!(window.get_audience().label, "everyone (3)");

    // With nobody chosen it is for the whole class.
    teacher.with_control("e");
    teacher.until("every screen is covered", || {
        students.iter().all(|student| student.eyes_up().as_deref() == Some("Eyes up, please"))
    });
    assert_eq!(window.get_attention(), "Eyes up for 3 students");
    teacher.until("the desks show it", || teacher.desks().iter().all(|desk| desk.eyes_up));

    teacher.click("LAB-02");
    assert_eq!(window.get_audience().label, "LAB-02");
    teacher.click("Lock mouse and keyboard");
    teacher.until("one is locked", || locked() == [false, true, false]);
    assert_eq!(
        window.get_attention(),
        "Eyes up for 3 students · Mouse and keyboard locked for LAB-02"
    );
    teacher.until("the desk shows it", || teacher.desks()[1].locked);

    // The same button ends it, for the chosen one only.
    teacher.click("End eyes up");
    teacher.until("one screen is free", || students[1].eyes_up().is_none());
    assert!(students[0].eyes_up().is_some() && students[1].pc.is_locked());

    // And one button ends everything, whoever is chosen.
    teacher.click("Give everything back");
    teacher.until("everyone can work", || {
        locked() == [false; 3] && students.iter().all(|student| student.eyes_up().is_none())
    });
    assert_eq!(window.get_attention(), "");
    teacher.close();
}

#[test]
fn eyes_up_can_say_anything() {
    let (teacher, students) = Teacher::with_class(1);
    teacher.app.window().invoke_open(SheetKind::EyesUp);
    teacher.fill("What the screens say", "Look at the board");
    teacher.click("Eyes up");
    let covered = || students[0].eyes_up().as_deref() == Some("Look at the board");
    teacher.until("the screen is covered", covered);
    assert_eq!(teacher.sheet(), SheetKind::None);

    // It is used again the next time.
    teacher.with_control("b");
    teacher.until("the screen is free", || students[0].eyes_up().is_none());
    teacher.with_control("e");
    teacher.until("the words are back", covered);
    teacher.close();
}

#[test]
fn a_message_shows_who_has_read_it() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    teacher.with_control("m");
    assert_eq!(teacher.sheet(), SheetKind::Write);
    teacher.click("Send");
    assert!(window.get_problem().starts_with("There is nothing to send yet"));
    teacher.fill("Message", "Save your work");
    teacher.click("Send");
    assert_eq!(
        (teacher.sheet(), teacher.toast().as_str()),
        (SheetKind::None, "Sent to everyone (2)")
    );
    teacher.until("it arrives", || students.iter().all(|s| s.letters().len() == 1));
    assert_eq!(students[0].letters()[0].letter.text, "Save your work");

    let id = students[0].letters()[0].letter.id;
    students[0].desk.student(StudentAction::Close(id));
    teacher.until("one has read it", || teacher.sent() == ["1 of 2 have read it"]);
    students[1].desk.student(StudentAction::Close(id));
    teacher.until("both have", || teacher.toast() == "Everyone has read your message");

    // It can be sent again without typing it.
    teacher.click("LAB-02");
    teacher.with_control("m");
    teacher.pick("Use a message from before", 0);
    teacher.click("Send");
    teacher.until("one gets it again", || students[1].letters().len() == 1);
    assert!(students[0].letters().is_empty());
    assert_eq!(teacher.toast(), "Sent to LAB-02");
    teacher.close();
}

#[test]
fn a_question_collects_answers() {
    let (teacher, students) = Teacher::with_class(3);
    let window = teacher.app.window();
    let answer = |student: &Student, choices: &[u8], text: &str| {
        let id = student.letters()[0].letter.id;
        let answer = Answer { choices: choices.to_vec(), text: text.into() };
        student.desk.student(StudentAction::Answer { id, answer });
    };
    teacher.main().holding(Key::Control, |actor| actor.holding(Key::Shift, |a| a.key("M")));
    assert_eq!(teacher.sheet(), SheetKind::Ask);
    teacher.fill("Question", "What falls in winter?");
    teacher.click("My own list");
    teacher.fill("Answer 1", "Rain");
    teacher.click("Ask");
    assert!(window.get_problem().starts_with("Give at least two answers"));
    teacher.fill("Answer 2", "Snow");
    teacher.click("Students can add their own words");
    teacher.click("Ask");
    assert_eq!(teacher.sheet(), SheetKind::None, "{}", window.get_problem());
    teacher.until("it arrives", || students.iter().all(|s| s.letters().len() == 1));

    answer(&students[0], &[1], "");
    answer(&students[1], &[1], "and\thail");
    teacher.until("answers come in", || teacher.sent() == ["2 of 3 have answered"]);
    teacher.click("What falls in winter?");
    assert_eq!(teacher.sheet(), SheetKind::Sent);
    let bars: Vec<_> = window.get_opened_bars().iter().map(|b| (b.label, b.count)).collect();
    let expected = [("Rain", 0), ("Snow", 2), ("In their own words", 1)];
    assert_eq!(bars, expected.map(|(label, count)| (label.into(), count)));
    // The open dialog follows.
    answer(&students[2], &[0], "");
    teacher.until("the last answer shows", || {
        window.get_opened_bars().row_data(0).unwrap().count == 1
    });

    teacher.click("Copy as a table");
    let table = "Student\tWhat falls in winter?\r\nLAB-01\tSnow\r\nLAB-02\tSnow: “and hail”\r\n\
                 LAB-03\tRain\r\n";
    assert_eq!(*teacher.clipboard.borrow(), table);
    teacher.click("Take it away");
    assert!(teacher.sheet() == SheetKind::None && teacher.sent().is_empty());

    // Asking one student brings the answer straight to the teacher.
    teacher.click("LAB-01");
    teacher.main().holding(Key::Control, |actor| actor.holding(Key::Shift, |a| a.key("M")));
    teacher.pick("Use a question from before", 0);
    teacher.click("Ask");
    teacher.until("only one is asked", || students[0].letters().len() == 1);
    assert!(students[1].letters().is_empty());
    answer(&students[0], &[1], "");
    teacher.until("the answer is told", || teacher.toast() == "LAB-01 answered: Snow");
    teacher.close();
}

#[test]
fn a_message_can_stay_until_it_is_taken_away() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    let held = || students.iter().filter(|student| student.pc.is_locked()).count();
    teacher.with_control("m");
    teacher.fill("Message", "Test in progress");
    teacher.click("Keep it open until I take it away");
    teacher.click("Lock mouse and keyboard while it is open");
    teacher.click("Send");
    teacher.until("both are held", || held() == 2);
    assert!(!students[0].letters()[0].can_close);
    assert_eq!(window.get_attention(), "A message stays open");

    // It outlives a dropout, which holds nobody up.
    for student in &students {
        student.pc.forget_shown();
    }
    teacher.handle().reconnect();
    let was_free = |student: &Student| student.pc.has_shown(|scene| scene.locked_by.is_none());
    teacher.until("the keyboards work meanwhile", || students.iter().all(was_free));
    teacher.until("both are held again", || held() == 2);

    teacher.click("Test in progress");
    teacher.click("Take it away");
    teacher.until("everyone can work", || held() == 0 && students[0].letters().is_empty());
    assert_eq!(window.get_attention(), "");
    teacher.close();
}

#[test]
fn hands_are_taken_down_beside_the_board() {
    let (teacher, students) = Teacher::with_class(2);
    for student in &students {
        student.desk.student(StudentAction::RaiseHand(true));
    }
    teacher.until("both hands are up", || teacher.app.window().get_audience().hands == 2);
    teacher.click("LAB-01");
    teacher.click("Take the hand down");
    teacher.until("one hand is down", || !students[0].pc.scene().hand_up);
    assert!(students[1].pc.scene().hand_up);
    teacher.main().key(Key::Escape);
    teacher.until("the other one is left", || teacher.app.window().get_audience().hands == 1);
    teacher.with_control("h");
    teacher.until("no hand is up", || !students[1].pc.scene().hand_up);
    teacher.close();
}

#[test]
fn the_teacher_helps_with_mouse_and_keyboard() {
    let (teacher, students) = Teacher::with_class(2);
    let look = teacher.look_at("LAB-01");
    let actor = teacher.stage.on(&look);
    let control = || students[0].watching().control;
    // Looking is not touching.
    actor.click(560.0, 400.0);
    actor.key("x");
    let (x, y) = centre(&look, "Help with mouse and keyboard");
    actor.click(x, y);
    teacher.until("the teacher has the mouse", || look.get_helping());
    assert_eq!(control().as_deref(), Some("Ms Okonkwo"));
    assert!(students[0].input().is_empty(), "nothing arrives before that");
    teacher.until("the desk shows it", || teacher.desks()[0].controlled);

    // The picture is in the middle of what is left between the bars.
    let middle = (560.0, 398.0);
    actor.click(middle.0, middle.1);
    actor.scroll(middle.0, middle.1, 60.0);
    actor.type_text("Hé");
    actor.holding(Key::Control, |actor| actor.key("c"));
    teacher.until("it all arrives", || {
        students[0].input().last() == Some(&InputEvent::Key { key: 0xA2, down: false })
    });
    let input = students[0].input();
    let place = |value: u16| (32300..33300).contains(&value);
    let button = |expected| {
        move |event: &InputEvent| {
            matches!(event, InputEvent::Button { button: PointerButton::Left, down, x, y }
                if *down == expected && place(*x) && place(*y))
        }
    };
    assert!(input.iter().any(button(true)) && input.iter().any(button(false)), "{input:?}");
    let key = |key, down| InputEvent::Key { key, down };
    let rest: Vec<InputEvent> = input
        .into_iter()
        .filter(|event| !matches!(event, InputEvent::Move { .. } | InputEvent::Button { .. }))
        .collect();
    let expected = [
        InputEvent::Wheel { dx: 0, dy: 120 },
        InputEvent::Text('H'),
        InputEvent::Text('é'),
        key(0xA2, true),
        key(0x43, true),
        key(0x43, false),
        key(0xA2, false),
    ];
    assert_eq!(rest, expected);

    // Nothing stays pressed when the teacher turns to another window.
    look.window().dispatch_event(WindowEvent::WindowActiveChanged(false));
    teacher
        .until("keys are let go", || students[0].input().last() == Some(&InputEvent::ReleaseAll));
    look.window().dispatch_event(WindowEvent::WindowActiveChanged(true));

    // Turning to another student gives this one their mouse back.
    let (x, y) = centre(&look, "Next student");
    actor.click(x, y);
    teacher.until("the mouse is theirs again", || control().is_none());
    assert!(!look.get_helping());
    assert_eq!(students[1].watching().control, None);
    teacher.close();
}

#[test]
fn help_can_start_beside_the_board_and_ends_with_the_window() {
    let (teacher, students) = Teacher::with_class(1);
    teacher.click("LAB-01");
    teacher.click("Help with mouse and keyboard");
    teacher.until("the window opens", || teacher.app.look_window().is_some());
    let look = teacher.app.look_window().unwrap();
    teacher.stage.show(&look, 1120.0, 760.0, 1.0).unwrap();
    teacher.until("the teacher has the mouse", || look.get_helping());

    // A dropout ends it, and it doesn't come back by itself.
    teacher.handle().reconnect();
    teacher.until("the mouse is theirs again", || !look.get_helping());
    teacher.until("the picture is back", || look.get_state() == DeskState::Live);
    assert!(!look.get_helping() && students[0].watching().control.is_none());

    let (x, y) = centre(&look, "Help with mouse and keyboard");
    teacher.stage.on(&look).click(x, y);
    teacher.until("the teacher has it again", || look.get_helping());
    look.window().dispatch_event(WindowEvent::CloseRequested);
    teacher.until("closing gives it back", || students[0].watching().control.is_none());
    teacher.close();
}

#[test]
fn a_picture_from_before_a_dropout_is_not_shown_after_it() {
    let (teacher, mut students) = Teacher::with_class(1);
    let look = teacher.look_at("LAB-01");
    let (pc, connection, picture) = teacher.last_close_up.lock().unwrap().clone().unwrap();

    teacher.runtime.block_on(students.remove(0).node.stop());
    teacher.until("it is gone", || look.get_state() == DeskState::Offline);
    // This one took its time.
    (teacher.media)(pc, connection, picture);
    let end = Instant::now() + Duration::from_millis(400);
    while Instant::now() < end {
        teacher.breathe();
        assert_eq!(look.get_state(), DeskState::Offline);
        std::thread::sleep(Duration::from_millis(5));
    }
    teacher.close();
}

#[test]
fn copied_text_goes_both_ways_if_the_teacher_wants() {
    let (teacher, students) = Teacher::with_class(1);
    let look = teacher.look_at("LAB-01");
    let pc = &students[0].pc;
    look.invoke_send_clipboard();
    assert_eq!(look.get_toast(), "You haven't copied any text");
    *teacher.clipboard.borrow_mut() = "https://example.org".into();
    look.invoke_send_clipboard();
    teacher.until("it was sent", || look.get_toast() == "LAB-01 can paste your text now");
    assert_eq!(pc.clipboard().unwrap(), "https://example.org");

    pc.set_clipboard("The answer is 42").unwrap();
    look.invoke_fetch_clipboard();
    teacher.until("it was fetched", || look.get_toast().starts_with("Copied."));
    assert_eq!(*teacher.clipboard.borrow(), "The answer is 42");

    // Without a word, once it is switched on and the teacher helps.
    look.invoke_toggle_help();
    teacher.until("the teacher has the mouse", || look.get_helping());
    look.set_share_clipboard(true);
    let actor = teacher.stage.on(&look);
    pc.set_clipboard("copied there").unwrap();
    actor.holding(Key::Control, |actor| actor.key("c"));
    teacher.until("it comes over", || *teacher.clipboard.borrow() == "copied there");
    // What both sides have needs no second trip. The student's PC keeps it even
    // if it has something better by now.
    pc.set_clipboard("a picture").unwrap();
    actor.holding(Key::Control, |actor| actor.key("v"));
    let pasted = || {
        let keys = students[0].input();
        keys.iter().filter(|e| **e == InputEvent::Key { key: 0x56, down: false }).count()
    };
    teacher.until("the key arrives", || pasted() == 1);
    assert_eq!(pc.clipboard().unwrap(), "a picture");
    *teacher.clipboard.borrow_mut() = "copied here".into();
    actor.holding(Key::Control, |actor| actor.key("v"));
    teacher.until("the key arrives again", || pasted() == 2);
    assert_eq!(pc.clipboard().unwrap(), "copied here", "the text was there before the key");
    teacher.close();
}

#[test]
fn keys_can_be_written_down_and_used_again() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    let run = Pressed::Keys(vec![KeyStep::Press {
        modifiers: Modifiers { windows: true, ..Modifiers::default() },
        key: 0x52,
    }]);
    teacher.with_control("k");
    teacher.fill("Keys", "Win+Q+R");
    teacher.click("Press");
    assert_eq!(
        window.get_problem(),
        "Line 1: “Q” can't be held down. Use Ctrl, Alt, Shift or Win."
    );
    teacher.fill("Keys", "Win+R");
    teacher.fill("Name", "Run box");
    teacher.click("Press");
    teacher.until("it was pressed", || teacher.toast() == "Pressed at everyone (2)");
    assert!(students.iter().all(|student| student.pc.pressed() == [run.clone()]));

    // It is offered here and in the close-up window.
    let look = teacher.look_at("LAB-01");
    assert_eq!(look.get_sequences().iter().collect::<Vec<_>>(), ["Run box"]);
    look.invoke_press_sequence(0);
    teacher.until("it was pressed again", || students[0].pc.pressed().len() == 2);
    teacher.with_control("k");
    teacher.click("Run box");
    teacher.click("Forget");
    assert_eq!(look.get_sequences().row_count(), 0);
    teacher.click("Press");
    teacher.until("a third time", || students[0].pc.pressed().len() == 3);
    assert_eq!(teacher.handle().settings().lesson.sequences[0].keys, "Win+R");
    teacher.close();
}

#[test]
fn a_refusal_is_explained() {
    let teacher = Teacher::new();
    let file = teacher.handle().create_enrolment(Role::Viewer, 1, vec![]).unwrap();
    let student = teacher.start_student(1, file);
    let address = student.node.address().to_string();
    teacher.runtime.block_on(teacher.handle().add_by_address(address)).unwrap();
    teacher.until("the screen shows", || {
        teacher.desks().first().is_some_and(|desk| desk.state == DeskState::Live)
    });
    let reason = "It didn't work for LAB-01: this needs the Teacher role";
    teacher.with_control("l");
    teacher.until("the reason is told", || teacher.toast() == reason);
    teacher.with_control("m");
    teacher.fill("Message", "Hello");
    teacher.click("Send");
    let missed = "0 of 1 have read it. 1 didn't get it";
    teacher.until("it is told again", || teacher.toast() == reason && teacher.sent() == [missed]);
    let look = teacher.look_at("LAB-01");
    look.invoke_toggle_help();
    let refused = "You can't help here right now: this needs the Teacher role";
    teacher.until("the window tells it too", || look.get_toast() == refused);
    assert!(!look.get_helping());
    teacher.close();
}

#[test]
fn desks_are_chosen_with_the_mouse_and_the_keyboard() {
    let (teacher, _students) = Teacher::with_class(4);
    let window = teacher.app.window();
    teacher.click("LAB-02");
    assert_eq!(teacher.chosen(), ["LAB-02"]);
    assert_eq!(window.get_selection().title, "LAB-02");
    teacher.main().holding(Key::Control, |_| teacher.click("LAB-04"));
    assert_eq!(teacher.chosen(), ["LAB-02", "LAB-04"]);
    assert_eq!(window.get_selection().count, 2);

    teacher.main().key(Key::Escape);
    assert!(teacher.chosen().is_empty());
    teacher.main().key(Key::Home);
    assert_eq!(teacher.chosen(), ["LAB-01"]);
    teacher.main().holding(Key::Shift, |actor| actor.key(Key::RightArrow));
    assert_eq!(teacher.chosen(), ["LAB-01", "LAB-02"]);
    teacher.main().holding(Key::Control, |actor| actor.key("a"));
    assert_eq!(teacher.chosen().len(), 4);

    // The menu acts on the desk under the pointer.
    let (x, y) = centre(window, "LAB-03");
    teacher.main().key(Key::Escape);
    teacher.main().right_click(x, y);
    assert_eq!(teacher.chosen(), ["LAB-03"]);
    // "Look at screen" is its first line.
    teacher.main().click(x + 60.0, y + 22.0);
    teacher.until("the menu works", || teacher.app.look_window().is_some());
    assert_eq!(teacher.app.look_window().unwrap().get_student(), "LAB-03");
    teacher.close();
}

#[test]
fn a_box_drawn_on_the_floor_chooses_the_desks_it_touches() {
    let (teacher, _students) = Teacher::with_class(3);
    let first = centre(teacher.app.window(), "LAB-01");
    let second = centre(teacher.app.window(), "LAB-02");
    teacher.main().drag((first.0, first.1 + 220.0), (second.0, second.1));
    assert_eq!(teacher.chosen(), ["LAB-01", "LAB-02"]);
    // Clicking the floor lets go of them.
    teacher.main().click(first.0, first.1 + 300.0);
    assert!(teacher.chosen().is_empty());
    teacher.close();
}

#[test]
fn desks_get_names_groups_and_places_that_last() {
    let (teacher, _students) = Teacher::with_class(3);
    let window = teacher.app.window();
    teacher.click("LAB-01");
    teacher.main().key(Key::F2);
    assert_eq!(teacher.sheet(), SheetKind::Rename);
    teacher.main().type_text("Amira Khan");
    teacher.main().key(Key::Return);
    assert!(teacher.names().contains(&"Amira Khan".to_owned()));
    assert_eq!(teacher.sheet(), SheetKind::None);

    teacher.main().holding(Key::Control, |_| teacher.click("LAB-02"));
    teacher.main().holding(Key::Control, |actor| actor.key("g"));
    assert_eq!(teacher.sheet(), SheetKind::Regroup);
    teacher.main().type_text("Year 8 / Set 2");
    teacher.click("Move");
    let groups: Vec<_> = window.get_group_filters().iter().collect();
    assert_eq!(groups, ["Everyone", "Year 8", "Year 8 / Set 2"]);

    window.set_group_filter(2);
    window.invoke_filter_changed();
    assert_eq!(teacher.names().len(), 2);
    assert_eq!(window.get_class_title(), "Year 8 / Set 2");
    window.set_group_filter(0);
    window.invoke_filter_changed();

    // Delete is an ordinary key while typing, not "remove these PCs".
    teacher.fill("Find a student", "ami");
    assert_eq!(teacher.sheet(), SheetKind::None);
    assert_eq!(teacher.names(), ["Amira Khan"]);
    teacher.main().key(Key::Escape);
    assert_eq!(teacher.names().len(), 3);

    // Drag a desk to another place in the room.
    teacher.click("Arrange desks");
    let before = place(&teacher, "LAB-03");
    let (x, y) = centre(window, "LAB-03");
    teacher.main().drag((x, y), (x + 120.0, y + 180.0));
    let after = place(&teacher, "LAB-03");
    assert!(after.0 > before.0 + 0.3 && after.1 > before.1 + 0.8, "{before:?} -> {after:?}");
    teacher.click("Done");

    let stored: ConsoleSettings =
        SettingsFile::new(teacher.folder.path().join("console.toml")).load().unwrap().value;
    let amira = stored.pcs.iter().find(|pc| pc.name == "LAB-01").unwrap();
    assert_eq!(amira.nickname.as_deref(), Some("Amira Khan"));
    assert_eq!(amira.group, ["Year 8", "Set 2"]);
    let moved = stored.pcs.iter().find(|pc| pc.name == "LAB-03").unwrap().place.unwrap();
    assert_eq!((moved.x, moved.y), after);
    teacher.close();
}

fn place(teacher: &Teacher, name: &str) -> (f32, f32) {
    let desk = teacher.desks().into_iter().find(|desk| desk.name == name).unwrap();
    (desk.x, desk.y)
}

#[test]
fn a_removed_pc_is_forgotten() {
    let (teacher, students) = Teacher::with_class(2);
    teacher.click("LAB-01");
    teacher.main().key(Key::Delete);
    assert_eq!(teacher.sheet(), SheetKind::Remove);
    teacher.click("Keep");
    assert_eq!(teacher.names().len(), 2);
    teacher.main().key(Key::Delete);
    // The side panel has a row with the same first word, so the names differ.
    teacher.click("Remove");
    teacher.until("it is gone", || teacher.names() == ["LAB-02"]);
    teacher.until("the student is told", || students[0].watching() == Watching::default());
    assert_eq!(students[1].watching().connected, ["Ms Okonkwo"]);
    teacher.close();
}

#[test]
fn settings_are_checked_and_take_effect() {
    let (teacher, students) = Teacher::with_class(1);
    let window = teacher.app.window();
    let open = || teacher.main().holding(Key::Control, |actor| actor.key(","));
    open();
    teacher.fill("Your name", " ");
    teacher.click("Save");
    assert!(window.get_problem().starts_with("Type your name"));
    teacher.fill("Your name", "Mr Lind");
    teacher.main().holding(Key::Control, |actor| actor.key("n"));
    assert_eq!(teacher.sheet(), SheetKind::Settings, "menus rest while a dialog is open");
    teacher.click("Dark");
    teacher.click("Save");
    assert_eq!(teacher.sheet(), SheetKind::None);
    teacher
        .until("the student sees the new name", || students[0].watching().connected == ["Mr Lind"]);
    let corner = window.window().take_snapshot().unwrap().as_slice()[(700 * 1280 + 100) as usize];
    assert!(corner.r < 60 && corner.g < 60, "the board is dark now: {corner:?}");
    teacher.close();
}

#[test]
fn pictures_stop_when_nobody_needs_them() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    let watched =
        || students.iter().filter(|student| !student.watching().on_wall.is_empty()).count();
    teacher.until("both are on the wall", || watched() == 2);

    teacher.click("Pause pictures");
    teacher.until("pictures stop", || watched() == 0);
    assert!(teacher.desks().iter().all(|desk| desk.state == DeskState::Paused));
    teacher.click("Resume pictures");
    teacher.until("pictures go on", || watched() == 2);

    // Too small to make anything out, so only names are shown.
    for _ in 0..8 {
        if window.get_desks_compact() {
            break;
        }
        teacher.click("Smaller pictures");
    }
    assert!(window.get_desks_compact());
    teacher.until("pictures stop again", || watched() == 0);
    teacher.close();
}

#[test]
fn trouble_shows_up_beside_the_board() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    assert_eq!(window.get_needs().row_count(), 0);
    students[0].pc.change_status(|status| status.screen = ScreenState::Protected);
    teacher.until("the desk says why there is no picture", || {
        teacher.desks().iter().any(|desk| desk.state == DeskState::Protected)
    });

    let mut students = students;
    let gone = students.pop().unwrap();
    teacher.runtime.block_on(gone.node.stop());
    drop(gone.folder);
    teacher.until("the lost PC is reported", || window.get_needs().row_count() == 1);
    assert_eq!(window.get_needs().row_data(0).unwrap().title, "LAB-02");
    assert!(teacher.desks().iter().any(|desk| desk.state == DeskState::Offline));
    assert_eq!(window.get_connected(), "1 of 2 connected");
    teacher.close();
}

#[test]
fn the_action_log_says_what_was_done() {
    let (teacher, students) = Teacher::with_class(1);
    teacher.click("LAB-01");
    teacher.main().holding(Key::Control, |actor| actor.key("s"));
    let window = teacher.app.window();
    teacher.until("the picture is saved", || window.get_toast().starts_with("Saved 1 picture in"));
    window.invoke_open(SheetKind::ActionLog);
    let rows: Vec<_> = window.get_action_log().iter().collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].action, "Saved a picture of the screen");
    assert_eq!((rows[0].pc.as_str(), rows[0].outcome.as_str()), ("LAB-01", "Done"));
    assert_eq!(rows[1].action, "Showed the screen on the board");
    drop(students);
    teacher.close();
}

#[test]
fn a_pc_enrolled_elsewhere_stays_out() {
    let teacher = Teacher::new();
    let stranger = {
        let other = Identity::generate().unwrap();
        let mut file = teacher.handle().create_enrolment(Role::Teacher, 1, vec![]).unwrap();
        file.console_key = other.public();
        teacher.start_student(9, file)
    };
    let address = stranger.node.address().to_string();
    let result = teacher.runtime.block_on(teacher.handle().add_by_address(address));
    assert!(result.is_err());
    teacher.breathe();
    assert!(teacher.names().is_empty());
    assert!(stranger.watching().connected.is_empty());
    teacher.close();
}

#[test]
fn an_empty_room_offers_a_practice_class() {
    let teacher = Teacher::new();
    teacher.click("Try a practice class");
    assert_eq!(teacher.practice_opened.get(), 1);
}

/// A room of 40 desks, which is too many for the usual size of a desk.
fn large_room() -> Vec<KnownPc> {
    let pc = |index: u8| KnownPc {
        key: PublicKey([index + 1; 32]),
        name: format!("LAB-{index:02}"),
        nickname: None,
        address: None,
        group: Vec::new(),
        place: Some(Place { x: f32::from(index % 8), y: f32::from(index / 8) }),
    };
    (0..40).map(pc).collect()
}

impl Teacher {
    /// Gives the window another size, and says how wide the desks are then.
    fn resize(&self, width: f32, height: f32) -> f32 {
        self.stage.show(self.app.window(), width, height, 1.0).unwrap();
        for _ in 0..5 {
            self.breathe();
        }
        self.app.window().get_tile()
    }

    fn everyone_is_in_view(&self) -> bool {
        let window = self.app.window();
        let bottom = window.get_plan_height() * window.get_step_y() + window.get_board_head();
        bottom < window.get_visible_height()
    }
}

#[test]
fn the_practice_class_starts_with_everyone_in_view() {
    let teacher = Teacher::open(large_room(), true);
    // Windows opens a window small and gives it its size a moment later.
    let small = teacher.resize(640.0, 480.0);
    let usual = teacher.resize(WIDTH, HEIGHT);
    assert!(small < usual && teacher.everyone_is_in_view());
    let large = teacher.resize(1900.0, 1000.0);
    assert!(usual < large && teacher.everyone_is_in_view());

    // From here on the size is the teacher's choice.
    teacher.click("Larger pictures");
    let chosen = teacher.app.window().get_tile();
    assert_eq!(teacher.resize(WIDTH, HEIGHT), chosen);
    teacher.click("Fit everyone in the window");
    assert_eq!(teacher.app.window().get_tile(), usual);
    teacher.close();
}

#[test]
fn the_window_remembers_where_it_was() {
    let teacher = Teacher::new();
    let window = teacher.app.window().window();
    let remembered = || {
        teacher.app.remember_view();
        teacher.handle().settings().view.window.unwrap()
    };
    let usual = remembered();
    assert_eq!((usual.width, usual.height), (WIDTH as u32, HEIGHT as u32));
    assert!(!usual.maximised);

    // While it fills the screen, it knows what to go back to.
    window.set_maximized(true);
    teacher.resize(1920.0, 1160.0);
    assert_eq!(remembered(), WindowPlace { maximised: true, ..usual });
    window.set_minimized(true);
    assert_eq!(remembered(), WindowPlace { maximised: true, ..usual });
    window.set_minimized(false);
    window.set_maximized(false);
    teacher.resize(1000.0, 700.0);
    let smaller = WindowPlace { width: 1000, height: 700, ..usual };
    assert_eq!(remembered(), smaller);

    let saved: ConsoleSettings =
        SettingsFile::new(teacher.folder.path().join("console.toml")).load().unwrap().value;
    assert_eq!(saved.view.window, Some(smaller));
    teacher.close();
}

#[test]
fn a_real_room_keeps_the_size_the_teacher_chose() {
    let teacher = Teacher::open(large_room(), false);
    let before = teacher.app.window().get_tile();
    assert_eq!(teacher.resize(1900.0, 1000.0), before);
    assert!(!teacher.everyone_is_in_view());
    teacher.close();
}
