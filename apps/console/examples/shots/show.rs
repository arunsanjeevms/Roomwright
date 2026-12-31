//! A console that nobody sees, used the way a teacher uses it.

use std::{
    cell::{Cell, RefCell},
    error::Error,
    fs, io,
    net::SocketAddr,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
use jiff::{Timestamp, tz::TimeZone};
use roomwright_console::{
    app::{App, Mailbox, Surroundings},
    files::Wanted,
    pictures::Pictures,
    practice::PracticeClass,
    profiles::{FIRST, Profiles},
    sign_in::SignIn,
    teachers::SignedIn,
    ui::{
        DeskState, DeskView, LookWindow, MainWindow, PlayerState, PlayerWindow, ReportsWindow,
        SheetKind, SignInWindow, TerminalWindow, Theme,
    },
};
use rw_cloud::{PretendDatabase, PretendServer, SharedAction, SharedHistory, SharedNote};
use rw_console::{
    Console, ConsoleConfig, ConsoleSettings, DatabaseSettings, EventGroup, FeedSettings,
    HistorySettings, KnownPc, Place, Secret, SendingSettings, SharedPc, Sound, StorageKind,
    StorageSettings,
};
use rw_link::Identity;
use rw_media::voice::{Listener, Singer, Tone};
use rw_proto::{PublicKey, UsageNote, Used};
use rw_ui::offscreen::{Actor, Stage, save_png};
use slint::{
    ComponentHandle, Global, LogicalPosition, LogicalSize, Model, ModelRc, Rgba8Pixel,
    SharedPixelBuffer, SharedString,
    language::ColorScheme,
    platform::{Key, WindowEvent},
};
use tempfile::TempDir;
use tokio::{runtime::Runtime, sync::Notify};

use crate::slide::{self, MadeUpScreen};

const PATIENCE: Duration = Duration::from_secs(90);
const SIZE: (f32, f32) = (1280.0, 800.0);
const LOOK_SIZE: (f32, f32) = (1120.0, 760.0);
const COMMAND_LINE_SIZE: (f32, f32) = (940.0, 620.0);
const PLAYER_SIZE: (f32, f32) = (1040.0, 760.0);
const REPORTS_SIZE: (f32, f32) = (1120.0, 780.0);
/// How often a window is drawn until nothing in there fades any more.
const AT_LEAST: usize = 3;
const AT_MOST: usize = 25;
/// Somewhere without a tooltip or anything that lights up.
const NOWHERE: (f32, f32) = (520.0, 2.0);
/// Where the wheel turns the side panel, how far each time, and where it surely ends.
const IN_THE_PANEL: (f32, f32) = (1130.0, 640.0);
const PANEL_STEP: f32 = 160.0;
const PANEL_AT_MOST: f32 = 960.0;

/// A picture that the teacher can hand out.
const PICTURE: &str = "The water cycle.png";

const PASSWORD: &str = "blue whale 7";

type Done = Result<(), Box<dyn Error>>;

/// What Mr Diaz did with his class in the art room, and what they did.
fn colleague(history: &mut SharedHistory) -> Done {
    const MINUTE: i64 = 60_000;
    let began = Timestamp::now().as_millisecond() - 55 * MINUTE;
    let class = ["Aisha Rahman", "Elif Demir", "Jack Murray", "Luca Bianchi", "Sofia Lind"];
    let key = |seat: usize| PublicKey([200 + seat as u8; 32]);
    let pcs: Vec<SharedPc> = class
        .iter()
        .enumerate()
        .map(|(seat, name)| SharedPc {
            pc: key(seat),
            name: format!("ART-{:02}", seat + 1),
            desk: (*name).into(),
            room: "Art room".into(),
        })
        .collect();
    history.tell_pcs(&pcs)?;
    let mut notes = Vec::new();
    for (seat, name) in class.iter().enumerate() {
        let user = name.split(' ').next().unwrap_or(name).to_lowercase();
        for part in 0..9 {
            let (began, long) = (began + part * 5 * MINUTE, 5 * MINUTE as u32);
            let used = match (part as usize + seat) % 4 {
                0 => ("Browser", "browser.exe"),
                _ => ("Draw", "draw.exe"),
            };
            let active = long - 20_000 * (seat as u32 + 1);
            let (name, file) = (used.0.into(), used.1.into());
            let used = Used::Program { name, file, front: long, active };
            let note = UsageNote { user: user.clone(), began, ended: began + 5 * MINUTE, used };
            notes.push(SharedNote { pc: key(seat), number: part as u64 + 1, note });
        }
    }
    history.add_notes(&notes)?;
    let done = [
        (1, "ART-03", "look.wall.start", ""),
        (4, "ART-03", "look.view.open", ""),
        (6, "ART-03", "look.view.close", ""),
        (9, "ART-05", "help.lock", ""),
        (12, "ART-05", "help.release", ""),
    ];
    let actions: Vec<SharedAction> = done
        .iter()
        .enumerate()
        .map(|(number, (minute, pc, action, detail))| SharedAction {
            // So late that they are at the top of the log.
            at: Timestamp::now().as_millisecond() - (12 - minute) * 100,
            number: number as u32,
            teacher: "Mr Diaz".into(),
            target: (*pc).into(),
            action: (*action).into(),
            detail: (*detail).into(),
            refused: None,
        })
        .collect();
    history.add_actions(&PublicKey([199; 32]), &actions)?;
    Ok(())
}

/// A teacher who says something now and then. Nothing is recorded or played.
fn made_up_sound() -> Sound {
    Sound {
        microphone: Arc::new(|| {
            let mut at = 0_usize;
            Ok(Box::new(Singer::new(move || {
                at += 1;
                // Four seconds of speaking, then room for an answer.
                let (word, syllable) = (at / 9, at % 9);
                let is_heard = at % 200 < 100 && syllable < 7;
                let loud = if is_heard { 0.16 / (1 + word * 7 % 5) as f64 } else { 0.0 };
                Tone::moment(180 + 20 * (word % 4) as u32, at, loud)
            })))
        }),
        speaker: Arc::new(|| Ok(Box::new(Listener::new(|| 55, |_| ())))),
    }
}

pub struct Show {
    out: PathBuf,
    scale: f32,
    /// Until when time has passed on the stage.
    last: Cell<Instant>,
    stage: Stage,
    app: Rc<App>,
    console: Console,
    class: Option<PracticeClass>,
    /// The class waits for it with its raised hand and its loose cable.
    cue: Arc<Notify>,
    runtime: Runtime,
    documents: PathBuf,
    /// How often a window is drawn at most until it lies still.
    patience: Cell<usize>,
    /// Whether there is a recording that can be watched.
    pub recorded: Cell<bool>,
    /// The text that the teacher copied last.
    clipboard: Rc<RefCell<String>>,
    folder: TempDir,
}

impl Show {
    pub fn open(out: &Path, scale: f32, with_class: bool) -> Result<Self, Box<dyn Error>> {
        let folder = TempDir::new()?;
        let runtime =
            tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let stage = Stage::set_up()?;
        let mailbox = Mailbox::new(|| ());
        let pictures = Pictures::start(mailbox.signals())?;
        let config = ConsoleConfig {
            zone: TimeZone::system(),
            sound: made_up_sound(),
            ..ConsoleConfig::new(folder.path().into())
        };
        let profiles = Profiles::new(folder.path());
        let identity = Arc::new(profiles.open(FIRST, "")?);
        let own = Identity::from_private((*identity.private_bytes()).into())?;
        let starting = Console::start(config, own, pictures.handler());
        let (console, events) = runtime.block_on(starting)?;
        let handle = console.handle();
        handle.change_settings(|settings| {
            settings.display_name = "Ms Okonkwo".into();
            settings.school = "Hill Road School".into();
        })?;
        let cue = Arc::new(Notify::new());
        let class = match with_class {
            true => {
                let starting = PracticeClass::start_on_cue(&handle, Arc::clone(&cue));
                Some(runtime.block_on(starting)?)
            }
            false => None,
        };
        let clipboard = Rc::<RefCell<String>>::default();
        let (copied, pasted) = (Rc::clone(&clipboard), Rc::clone(&clipboard));
        let documents = folder.path().join("Documents");
        let lesson = lesson_files(&documents)?;
        slide::save(&stage, &documents.join(PICTURE))?;
        let around = Surroundings {
            place_window: Box::new(|_, _, _| ()),
            raise: Box::new(|_| ()),
            ask_where: Box::new(|_, _, done| done(None)),
            ask_which: Box::new(move |wanted, done| {
                let fitting = lesson.iter().filter(|(kind, _)| *kind == wanted);
                done(fitting.map(|(_, path)| path.clone()).collect());
            }),
            search_targets: Box::new(Vec::<SocketAddr>::new),
            own_addresses: Box::new(|| vec!["ROOM-4".into(), "10.0.4.2".into()]),
            picture_folder: folder.path().join("Pictures"),
            documents: documents.clone(),
            show_folder: Box::new(|_| Ok(())),
            copy: Box::new(move |text| {
                text.clone_into(&mut copied.borrow_mut());
                Ok(())
            }),
            paste: Box::new(move || Ok(pasted.borrow().clone())),
            teacher: Some(SignedIn { profiles, id: FIRST, identity }),
            open_guide: Box::new(|| Ok(())),
            open_practice: None,
            screen: Box::new(MadeUpScreen::new(&stage)?),
            keep_key: Box::new(|_| Ok(())),
            keep_secret: Box::new(|_, _| Ok(())),
            plays_video: Box::new(|| true),
            sound_alarm: Box::new(|| {}),
            zone: TimeZone::system(),
        };
        let app = App::start(handle, events, pictures, mailbox, around, runtime.handle().clone())?;
        stage.show(app.window(), SIZE.0, SIZE.1, scale)?;
        let show = Self {
            out: out.to_owned(),
            scale,
            last: Cell::new(Instant::now()),
            patience: Cell::new(AT_MOST),
            recorded: Cell::default(),
            stage,
            app,
            console,
            class,
            cue,
            runtime,
            documents,
            clipboard,
            folder,
        };
        show.colours(ColorScheme::Light);
        if with_class {
            show.until("everyone's screen is on the board", || {
                show.desks().iter().all(|desk| desk.state == DeskState::Live)
            });
            // Memory was taken from one of the PCs last night.
            show.until("the alarm", || !show.window().get_alarm().is_empty());
        }
        Ok(show)
    }

    /// Priya puts a hand up, and Femi's PC loses its power.
    pub fn let_things_happen(&self) {
        self.cue.notify_one();
        self.until("a hand is up and a PC is off", || {
            let desks = self.desks();
            let is_off =
                |desk: &DeskView| matches!(desk.state, DeskState::Off | DeskState::Offline);
            desks.iter().any(|desk| desk.hand) && desks.iter().any(is_off)
        });
        self.wait(Duration::from_millis(300));
    }

    pub fn close(self) {
        let Self { app, console, class, runtime, .. } = self;
        drop(app);
        if let Some(class) = class {
            runtime.block_on(class.stop());
        }
        runtime.block_on(console.stop());
    }

    fn breathe(&self) {
        self.app.pump();
        let time = self.last.get().elapsed();
        self.last.set(self.last.get() + time);
        self.stage.skip(time);
    }

    /// Lets the class go on in real time.
    pub fn wait(&self, time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end {
            self.breathe();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn until(&self, what: &str, check: impl Fn() -> bool) {
        let end = Instant::now() + PATIENCE;
        while !check() {
            if Instant::now() > end {
                let _ = self.save("stuck");
                panic!("gave up waiting until {what}, see stuck.png");
            }
            self.wait(Duration::from_millis(20));
        }
    }

    pub fn main(&self) -> Actor<'_, MainWindow> {
        self.stage.on(self.app.window())
    }

    pub fn desks(&self) -> Vec<DeskView> {
        self.app.window().get_desks().iter().collect()
    }

    /// What the bar above the board says about the screen on show.
    pub fn shared(&self) -> String {
        self.app.window().get_share().text.into()
    }

    pub fn sees(&self, name: &str) -> bool {
        find(self.app.window(), name).is_some()
    }

    /// Clicks whatever has this name, further down in the side panel if need be.
    pub fn click(&self, name: &str) {
        let (x, y) = IN_THE_PANEL;
        let mut down = 0.0;
        while !self.sees(name) && down < PANEL_AT_MOST {
            self.main().scroll(x, y, -PANEL_STEP);
            down += PANEL_STEP;
        }
        click_in(self, self.app.window(), name);
        if down > 0.0 {
            self.main().scroll(x, y, down);
            self.main().move_to(NOWHERE.0, NOWHERE.1);
        }
    }

    pub fn type_text(&self, text: &str) {
        for letter in text.chars() {
            match letter {
                '\n' => self.main().key(Key::Return),
                letter => self.main().type_text(letter.encode_utf8(&mut [0; 4])),
            }
        }
        self.breathe();
    }

    pub fn with_control(&self, key: &str) {
        self.main().holding(Key::Control, |actor| actor.key(key));
        self.wait(Duration::from_millis(50));
    }

    /// Opens what a menu entry opens. Menus themselves belong to Windows.
    pub fn menu(&self, entry: &str) {
        self.app.window().invoke_open(match entry {
            "Add student PCs…" => SheetKind::AddPcs,
            "Settings…" => SheetKind::Settings,
            "Action log…" => SheetKind::ActionLog,
            "PC report…" => SheetKind::System,
            "Events for other systems…" => SheetKind::Events,
            "Shared history…" => SheetKind::History,
            "About Roomwright" => SheetKind::About,
            "Eyes up in other words…" => SheetKind::EyesUp,
            other => panic!("there is no menu entry {other:?}"),
        });
        self.wait(Duration::from_millis(50));
    }

    /// Opens a list and takes one of its options, counted from the top.
    pub fn pick(&self, list: &str, option: u8) {
        let element = find(self.app.window(), list).expect("there is such a list");
        let (at, size) = (element.absolute_position(), element.size());
        let (x, y) = (at.x + size.width / 2.0, at.y + size.height / 2.0);
        self.main().click(x, y);
        // The list opens just below. Each option is 32 pixels high.
        self.main().click(x, y + 17.0 + 8.0 + 32.0 * (f32::from(option) + 0.5));
        self.wait(Duration::from_millis(50));
    }

    /// Someone drags files across the window.
    pub fn hover(&self, is_there: bool) {
        self.app.hovering(is_there);
        self.wait(Duration::from_millis(50));
    }

    pub fn drop_picture(&self) {
        self.app.dropped(vec![self.documents.join(PICTURE)]);
        self.wait(Duration::from_millis(100));
    }

    /// In bytes per second.
    pub fn limit_speed(&self, limit: Option<u64>) {
        self.console.handle().set_speed_limit(limit);
    }

    /// Tries to close the window.
    pub fn close_window(&self) -> bool {
        self.app.may_close()
    }

    pub fn window(&self) -> &MainWindow {
        self.app.window()
    }

    /// Closes a dialog, and then lets go of whoever is chosen.
    pub fn escape(&self) {
        self.main().key(Key::Escape);
        self.wait(Duration::from_millis(30));
    }

    pub fn colours(&self, scheme: ColorScheme) {
        Theme::get(self.app.window()).invoke_choose(scheme);
        // The colours fade from one to the other, beginning with the next picture. Typing
        // has put this stage's clock ahead, so it has to be told to go on.
        let _ = self.main().picture();
        self.stage.wait(Duration::from_millis(300));
    }

    /// Opens a student's screen in the close-up window for a while.
    pub fn look_at(&self, name: &str, action: impl FnOnce(&Look) -> Done) -> Done {
        if !self.sees("Look at this screen") {
            self.click(name);
        }
        self.click("Look at this screen");
        let window = self.app.look_window().ok_or("no close-up window")?;
        self.stage.show(&window, LOOK_SIZE.0, LOOK_SIZE.1, self.scale)?;
        self.until("the picture arrives", || {
            window.get_state() == DeskState::Live && window.get_picture().size().width > 0
        });
        self.wait(Duration::from_millis(1_500));
        let look = Look { show: self, window };
        let done = action(&look);
        look.window.window().dispatch_event(WindowEvent::CloseRequested);
        self.wait(Duration::from_millis(100));
        done
    }

    /// Opens the command line of whoever is chosen for a while.
    pub fn command_line(&self, action: impl FnOnce(&CommandLine) -> Done) -> Done {
        self.click("Command line");
        let window = self.app.command_line_windows().pop().ok_or("no command line")?;
        self.stage.show(&window, COMMAND_LINE_SIZE.0, COMMAND_LINE_SIZE.1, self.scale)?;
        self.until("it is open", || !window.get_opening());
        self.wait(Duration::from_millis(300));
        let line = CommandLine { show: self, window };
        let done = action(&line);
        line.window.window().dispatch_event(WindowEvent::CloseRequested);
        self.wait(Duration::from_millis(100));
        done
    }

    pub fn dialog(&self, sheet: SheetKind) {
        self.window().invoke_open(sheet);
        self.wait(Duration::from_millis(50));
    }

    /// For a moment, the library has a server on which some of the class are working.
    pub fn library(&self, action: impl FnOnce(&Self) -> Done) -> Done {
        const SERVER: &str = "LIBRARY-TS";
        let handle = self.console.handle();
        let before = handle.settings().pcs;
        let desk = |name: &str| before.iter().position(|pc| pc.label() == name);
        // Nobody is working at the server itself.
        let server = desk("Leo Rossi").ok_or("a server")?;
        let on_it: Option<Vec<_>> = [
            ("Amira Khan", "amira.khan"),
            ("Ben Otieno", "ben.otieno"),
            ("Dev Patel", "dev.patel"),
            ("Kira Tanaka", "kira.tanaka"),
            ("Maya Cohen", "maya.cohen"),
            ("Olivia Costa", "olivia.costa"),
            ("Tala Haddad", "tala.haddad"),
        ]
        .into_iter()
        .map(|(name, account)| Some((desk(name)?, account)))
        .collect();
        let on_it = on_it.ok_or("somebody on the server")?;
        let set_up = |index: usize, name: String, place: usize| KnownPc {
            name,
            nickname: None,
            group: vec!["Library".into()],
            place: Some(Place { x: (place % 4) as f32, y: (place / 4) as f32 }),
            ..before[index].clone()
        };
        let mut there = vec![(server, set_up(server, SERVER.into(), 0))];
        for (place, (index, account)) in on_it.into_iter().enumerate() {
            let desk = set_up(index, account.into(), place + 1);
            there.push((index, KnownPc { server: Some(before[server].key), ..desk }));
        }
        handle.change_settings(|settings| {
            for (index, pc) in there {
                settings.pcs[index] = pc;
            }
        })?;
        self.draw_again()?;
        let window = self.window();
        let group = window.get_group_filters().iter().position(|group| group == "Library");
        window.set_group_filter(group.ok_or("the library")? as i32);
        window.invoke_filter_changed();
        self.wait(Duration::from_millis(1_500));
        let done = action(self);
        window.set_group_filter(0);
        window.invoke_filter_changed();
        handle.change_settings(|settings| settings.pcs = before)?;
        self.draw_again()?;
        done
    }

    /// After the settings have changed behind the window's back.
    fn draw_again(&self) -> Done {
        let name = "Zoe Papadakis";
        self.click(name);
        self.window().invoke_rename(name.into());
        self.escape();
        Ok(())
    }

    /// Two colleagues begin to use this PC, one of them without a password.
    pub fn colleagues(&self) -> Done {
        let profiles = Profiles::new(self.folder.path());
        let identity = profiles.open(FIRST, "")?;
        for (name, password) in [("Mr Lind", Some(PASSWORD)), ("Dr Adler", None)] {
            let settings =
                ConsoleSettings { display_name: name.into(), ..ConsoleSettings::default() };
            profiles.add(&identity, &settings, password)?;
        }
        Ok(profiles.set_password(FIRST, &identity, Some(PASSWORD))?)
    }

    /// The window that comes before the console, for the first few of the teachers.
    pub fn sign_in(&self, teachers: usize, action: impl FnOnce(&Door) -> Done) -> Done {
        let profiles = Profiles::new(self.folder.path());
        let mut all = profiles.list()?;
        all.truncate(teachers);
        let sign_in = SignIn::new(profiles, all, |_, _| ())?;
        let height = sign_in.window().get_usual_height();
        self.stage.show(sign_in.window(), 420.0, height, self.scale)?;
        action(&Door { show: self, sign_in })
    }

    /// Looks at reports for a while.
    pub fn reports(&self, action: impl FnOnce(&Reports) -> Done) -> Done {
        self.window().invoke_open_reports();
        self.wait(Duration::from_millis(50));
        let window = self.app.reports_window().ok_or("no window for reports")?;
        self.stage.show(&window, REPORTS_SIZE.0, REPORTS_SIZE.1, self.scale)?;
        // Every PC has a lot to tell when the class begins.
        self.wait(Duration::from_secs(3));
        let reports = Reports { show: self, window };
        let done = action(&reports);
        reports.window.window().dispatch_event(WindowEvent::CloseRequested);
        self.wait(Duration::from_millis(100));
        done
    }

    /// Where the newest recording of a student is in the open dialog.
    fn recording_of(&self, name: &str) -> i32 {
        let all = self.window().get_recordings();
        all.iter().position(|row| row.name == name && !row.running).expect("a recording") as i32
    }

    pub fn choose_recording(&self, name: &str) {
        self.window().invoke_choose_recording(self.recording_of(name));
        self.wait(Duration::from_millis(50));
    }

    /// From now on, recordings can be sent to a made-up storage on this PC, at most this
    /// many kilobytes a second.
    pub fn storage(&self, fastest: Option<u32>) -> Result<PretendServer, Box<dyn Error>> {
        let server = PretendServer::start();
        let storage = StorageSettings {
            kind: Some(StorageKind::S3),
            address: server.address(""),
            region: "eu-west-2".into(),
            bucket: "hill-school-recordings".into(),
            user: "ROOM4".into(),
            fastest,
            ..StorageSettings::default()
        };
        let settings = SendingSettings { since: None, storage };
        self.console.handle().set_sending(settings, Some(Secret::new("made up")))?;
        Ok(server)
    }

    pub fn no_storage(&self) -> Done {
        self.console.handle().set_sending(SendingSettings::default(), None)?;
        self.wait(Duration::from_millis(200));
        Ok(())
    }

    /// From now on, a made-up system on this PC hears about most of what happens.
    pub fn events(&self) -> Result<PretendServer, Box<dyn Error>> {
        let server = PretendServer::start();
        let groups = [EventGroup::Presence, EventGroup::Equipment, EventGroup::Actions];
        let settings = FeedSettings { is_on: true, groups: groups.to_vec() };
        let secret = Secret::new("whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw");
        self.console.handle().set_feed(settings, &server.address("/room-4"), Some(secret))?;
        self.console.handle().note("events.change", "", "");
        Ok(server)
    }

    pub fn no_events(&self) -> Done {
        self.console.handle().set_feed(FeedSettings::default(), "", None)?;
        self.wait(Duration::from_millis(200));
        Ok(())
    }

    /// From now on, this console shares its history with the made-up one of a colleague.
    pub fn history(&self) -> Result<PretendDatabase, Box<dyn Error>> {
        let password = Secret::new("made up");
        let database = PretendDatabase::start(&password);
        colleague(&mut SharedHistory::open(&database.settings(), &password)?)?;
        let settings = HistorySettings {
            is_on: true,
            database: database.settings(),
            ..HistorySettings::default()
        };
        let console = self.console.handle();
        console.set_history(settings, Some(password))?;
        let is_there = || {
            let state = console.history();
            state.arrived.is_some() && state.waiting == 0
        };
        self.until("everything is there", is_there);
        Ok(database)
    }

    /// Settings for a server that has shown a certificate, with nothing shared yet.
    pub fn unknown_server(&self, address: &str) -> Done {
        let database = DatabaseSettings {
            address: address.into(),
            database: "roomwright".into(),
            user: "room4".into(),
            certificate: "3F:9A:51:C0:7E:24:B8:6D:1C:F3:88:0A:E5:47:92:BD:\
                          60:2B:D4:19:7C:AE:35:F8:03:9E:6B:51:C7:2D:84:FA"
                .into(),
        };
        let settings = HistorySettings { database, ..HistorySettings::default() };
        self.console.handle().set_history(settings, Some(Secret::new("made up")))?;
        Ok(())
    }

    pub fn no_history(&self) -> Done {
        self.console.handle().set_history(HistorySettings::default(), None)?;
        self.wait(Duration::from_millis(200));
        Ok(())
    }

    /// Watches the newest recording of a student for a while.
    pub fn play(&self, name: &str, action: impl FnOnce(&Playing) -> Done) -> Done {
        self.window().invoke_play_recording(self.recording_of(name));
        self.wait(Duration::from_millis(50));
        let window = self.app.player_window().ok_or("no window for recordings")?;
        self.stage.show(&window, PLAYER_SIZE.0, PLAYER_SIZE.1, self.scale)?;
        self.until("it plays", || window.get_state() == PlayerState::Ready);
        let player = Playing { show: self, window };
        let done = action(&player);
        player.window.window().dispatch_event(WindowEvent::CloseRequested);
        self.wait(Duration::from_millis(100));
        done
    }

    pub fn save(&self, name: &str) -> Done {
        self.photograph(self.window(), name)
    }

    pub fn draw(&self) -> Done {
        self.main().picture()?;
        Ok(())
    }

    /// Saves what is over in a moment.
    pub fn save_quickly(&self, name: &str) -> Done {
        self.patience.set(1);
        let saved = self.save(name);
        self.patience.set(AT_MOST);
        saved
    }

    /// Saves a picture of a window, and beside it a list of what moves in there, so that
    /// `cargo xtask shots` doesn't take that for a mistake.
    fn photograph(&self, window: &impl ComponentHandle, name: &str) -> Done {
        self.photograph_with(window, name, None)
    }

    /// The same for a window with one more kind of element whose contents depend on the moment.
    fn photograph_with(
        &self,
        window: &impl ComponentHandle,
        name: &str,
        also: Option<&str>,
    ) -> Done {
        let actor = self.stage.on(window);
        let mut last = actor.picture()?;
        // Whatever fades or slides begins to do so when it is drawn for the first time, and
        // may start something else when it is over.
        for drawn in 1..=self.patience.get() {
            self.wait(Duration::from_millis(200));
            let now = actor.picture()?;
            let is_same = still_places(&now, self.scale, &parts_of(window, also))
                .all(|at| last.as_slice().get(at) == now.as_slice().get(at));
            last = now;
            if is_same && drawn >= AT_LEAST {
                break;
            }
        }
        save_png(&self.out.join(format!("{name}.png")), &last)?;
        let mut list: Vec<String> = Vec::new();
        for Part { moves, at, size } in parts_of(window, also) {
            let what = if moves { "moves" } else { "still" };
            let line = format!("{what} {} {} {} {}", at.x, at.y, size.width, size.height);
            // The search finds some parts more than once.
            if !list.contains(&line) {
                list.push(line);
            }
        }
        Ok(fs::write(self.out.join(format!("{name}.txt")), list.join("\n"))?)
    }

    /// Photographs the strip on the shared monitor.
    pub fn save_strip(&self, name: &str) -> Done {
        let strip = self.app.strip().ok_or("no strip")?;
        // It is as wide as what it says.
        self.stage.show(&strip, 200.0, 46.0, self.scale)?;
        let width = strip.get_needed_width();
        let strip = self.stage.show(&strip, width, 46.0, self.scale)?;
        strip.save(&self.out.join(format!("{name}.png")))
    }
}

/// A place in a window that is known to move, or to lie still in front of such a place.
struct Part {
    moves: bool,
    at: LogicalPosition,
    size: LogicalSize,
}

/// Where a window never looks the same twice: what students see, short messages, voices and
/// how far something is. A dialog lies in front of all that and stays still. Later ones lie
/// in front of earlier ones.
fn parts_of(window: &impl ComponentHandle, also: Option<&str>) -> Vec<Part> {
    let also = also.map(ToOwned::to_owned);
    let moves = move |part: &ElementHandle| {
        let kind = part.type_name()?;
        match kind.as_str() {
            "Image" | "Toast" | "Wave" | "Activity" | "Meter" => Some(true),
            "ProgressBar" | "TransferLine" | "AnswerRow" | "Bar" | "DayChart" => Some(true),
            // Some of them began at the same time, so their order is a matter of luck.
            "RecordingLine" => Some(true),
            kind if also.as_deref() == Some(kind) => Some(true),
            _ => (part.accessible_role() == Some(AccessibleRole::Groupbox)).then_some(false),
        }
    };
    let found = ElementQuery::from_root(window)
        .match_descendants()
        .match_predicate({
            let moves = moves.clone();
            move |part| moves(part).is_some()
        })
        .find_all();
    let part = |part: ElementHandle| Part {
        moves: moves(&part) == Some(true),
        at: part.absolute_position(),
        size: part.size(),
    };
    found.into_iter().map(part).collect()
}

/// Some pixels of every part that should lie still.
fn still_places(
    picture: &SharedPixelBuffer<Rgba8Pixel>,
    scale: f32,
    parts: &[Part],
) -> impl Iterator<Item = usize> {
    const APART: usize = 3;
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let columns = width.div_ceil(APART);
    let mut is_still = vec![true; columns * height.div_ceil(APART)];
    let place = |from: f32, long: f32, end: usize| {
        let place = |at: f32| ((at * scale).max(0.0) as usize).div_ceil(APART);
        place(from).min(end)..place(from + long + 1.0).min(end)
    };
    for part in parts {
        for row in place(part.at.y, part.size.height, height.div_ceil(APART)) {
            let columns = place(part.at.x, part.size.width, columns).map(|at| row * columns + at);
            columns.for_each(|at| is_still[at] = !part.moves);
        }
    }
    let still = is_still.into_iter().enumerate().filter(|(_, is_still)| *is_still);
    still.map(move |(at, _)| at / columns * APART * width + at % columns * APART)
}

/// What the teacher has for this lesson, and how it is picked.
fn lesson_files(documents: &Path) -> io::Result<Vec<(Wanted, PathBuf)>> {
    let photos = documents.join("Photos of the river");
    fs::create_dir_all(&photos)?;
    for (number, size) in [2_310, 1_870, 2_640, 1_490, 2_050].into_iter().enumerate() {
        let photo = photos.join(format!("River {}.jpg", number + 1));
        fs::write(photo, vec![0; size * 1024])?;
    }
    let games = documents.join("Games.txt");
    fs::write(&games, "chess.exe\nstar*.exe\nC:\\Games\n")?;
    let class = documents.join("Class 9B.csv");
    let names = "PC,Name,Group\nLAB-01,Aisha Rahman,Class 9B\nLAB-02,Ben Otieno,Class 9B\n\
                 LAB-03,Clara Dietz,Class 9B\nLAB-04,Dev Patel,\nLAB-05,Emre Aydin,Class 9B\n\
                 LAB-06,Freya Holm,Class 9B\nLAB-31,Gustav Ek,Class 9B\n";
    fs::write(&class, names)?;
    let mut files = vec![
        (Wanted::Names, class),
        (Wanted::Folders, photos),
        (Wanted::Place, documents.to_owned()),
        (Wanted::List, games),
    ];
    for (name, size) in [("Worksheet 4.docx", 38), ("Reading list.pdf", 214)] {
        let file = documents.join(name);
        fs::write(&file, vec![0; size * 1024])?;
        files.push((Wanted::Files, file));
    }
    Ok(files)
}

pub struct Look<'a> {
    show: &'a Show,
    window: LookWindow,
}

impl Look<'_> {
    pub fn window(&self) -> &LookWindow {
        &self.window
    }

    fn actor(&self) -> Actor<'_, LookWindow> {
        self.show.stage.on(&self.window)
    }

    /// Clicks on the student's screen, at a place from 0 to 1.
    pub fn click_picture(&self, x: f32, y: f32) {
        let element = find(&self.window, "The student's screen").expect("there is a picture");
        let (at, size) = (element.absolute_position(), element.size());
        self.actor().click(at.x + size.width * x, at.y + size.height * y);
        self.show.wait(Duration::from_millis(100));
    }

    pub fn type_text(&self, text: &str) {
        self.actor().type_text(text);
    }

    pub fn save(&self, name: &str) -> Done {
        self.show.photograph(&self.window, name)
    }
}

/// The window with a student's command line.
pub struct CommandLine<'a> {
    show: &'a Show,
    window: TerminalWindow,
}

impl CommandLine<'_> {
    fn actor(&self) -> Actor<'_, TerminalWindow> {
        self.show.stage.on(&self.window)
    }

    pub fn type_text(&self, text: &str) {
        self.actor().type_text(text);
        // Each letter takes a moment on this stage, which has to pass here as well.
        let letters = u32::try_from(text.chars().count()).unwrap_or(0);
        self.show.wait(Duration::from_millis(40) * letters + Duration::from_millis(100));
    }

    pub fn run(&self, command: &str) {
        self.type_text(command);
        self.actor().key(Key::Return);
        self.show.wait(Duration::from_millis(250));
    }

    pub fn mark_all(&self) {
        self.actor().holding(Key::Control, |_| {
            self.actor().holding(Key::Shift, |actor| actor.key("a"));
        });
        self.show.wait(Duration::from_millis(200));
    }

    pub fn paste(&self, text: &str) {
        text.clone_into(&mut self.show.clipboard.borrow_mut());
        self.actor().holding(Key::Control, |actor| actor.key("v"));
        self.show.wait(Duration::from_millis(100));
    }

    pub fn click(&self, name: &str) {
        click_in(self.show, &self.window, name);
        self.show.wait(Duration::from_millis(250));
    }

    pub fn colours(&self, scheme: ColorScheme) {
        Theme::get(&self.window).invoke_choose(scheme);
    }

    pub fn save(&self, name: &str) -> Done {
        self.show.photograph(&self.window, name)
    }
}

/// The window in which a recording is watched.
pub struct Playing<'a> {
    show: &'a Show,
    window: PlayerWindow,
}

impl Playing<'_> {
    pub fn jump_to_the_middle(&self) {
        click_in(self.show, &self.window, "Pause");
        self.window.set_position(self.window.get_length() * 0.6);
        self.window.invoke_moved();
        self.show.wait(Duration::from_millis(400));
    }

    /// Says where a real recording would be, instead of this example's folder.
    pub fn at(&self, folder: &str) {
        let note: String = self.window.get_note().into();
        let day = note.split(" · ").next().unwrap_or_default();
        let mut parts = note.rsplit('\\');
        let (file, date) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
        self.window.set_note(format!("{day} · {folder}\\{date}\\{file}").into());
    }

    pub fn colours(&self, scheme: ColorScheme) {
        Theme::get(&self.window).invoke_choose(scheme);
    }

    pub fn save(&self, name: &str) -> Done {
        self.show.photograph(&self.window, name)
    }
}

/// The window that asks who is teaching.
pub struct Door<'a> {
    show: &'a Show,
    sign_in: Rc<SignIn>,
}

impl Door<'_> {
    fn window(&self) -> &SignInWindow {
        self.sign_in.window()
    }

    pub fn colours(&self, scheme: ColorScheme) {
        Theme::get(self.window()).invoke_choose(scheme);
    }

    pub fn click(&self, name: &str) {
        click_in(self.show, self.window(), name);
        self.show.wait(Duration::from_millis(100));
    }

    pub fn type_text(&self, text: &str) {
        self.show.stage.on(self.window()).type_text(text);
        self.show.breathe();
    }

    pub fn save(&self, name: &str) -> Done {
        self.show.photograph(self.window(), name)
    }
}

/// The window with reports.
pub struct Reports<'a> {
    show: &'a Show,
    window: ReportsWindow,
}

impl Reports<'_> {
    /// Asks for something by the words of the lists.
    pub fn ask(&self, subject: &str, way: &str, period: &str, words: &str) {
        let place = |list: ModelRc<SharedString>, wanted: &str| {
            list.iter().position(|option| option == wanted).expect("there is such an option") as i32
        };
        let window = &self.window;
        window.set_subject(place(window.get_subjects(), subject));
        window.invoke_other_subject();
        window.set_way(place(window.get_ways(), way));
        window.set_period(place(window.get_periods(), period));
        window.set_words(words.into());
        window.invoke_ask();
        // It is asked once nothing has changed for a moment.
        self.show.wait(Duration::from_millis(400));
        self.show.breathe();
        self.show.breathe();
        self.show.until("the report is there", || !window.get_busy());
    }

    /// Counts the notes of every console, or only of this one again.
    pub fn everywhere(&self, is_everywhere: bool) {
        self.window.set_from_where(i32::from(is_everywhere));
    }

    pub fn point_at_the_chart(&self) {
        self.show.stage.on(&self.window).move_to(REPORTS_SIZE.0 * 0.55, 260.0);
    }

    pub fn choose_notes(&self) {
        self.window.invoke_choose_notes();
    }

    pub fn colours(&self, scheme: ColorScheme) {
        Theme::get(&self.window).invoke_choose(scheme);
    }

    pub fn save(&self, name: &str) -> Done {
        // Every day has another report.
        self.show.photograph_with(&self.window, name, Some("ListView"))
    }
}

fn find(window: &impl ComponentHandle, name: &str) -> Option<ElementHandle> {
    // Drawing makes the window build whatever has just appeared.
    let _ = window.window().take_snapshot();
    ElementHandle::find_by_accessible_label(window, name).last()
}

/// Clicks whatever a screen reader calls by this name.
pub fn click_in(show: &Show, window: &impl ComponentHandle, name: &str) {
    let element = find(window, name).unwrap_or_else(|| panic!("there is no {name:?}"));
    let (at, size) = (element.absolute_position(), element.size());
    let actor = show.stage.on(window);
    actor.click(at.x + size.width / 2.0, at.y + size.height / 2.0);
    actor.move_to(NOWHERE.0, NOWHERE.1);
    show.wait(Duration::from_millis(30));
}
