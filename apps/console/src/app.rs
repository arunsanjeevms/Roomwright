//! Connects the windows to the console core.
//!
//! Everything here runs on the interface thread. Work that takes time runs on
//! the async runtime and comes back through the [`Mailbox`].

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    net::{Ipv6Addr, SocketAddr},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use jiff::{Timestamp, tz::TimeZone};
use rw_console::{
    CAMERA, Colours, ConsoleEvent, ConsoleHandle, LinkState, LoggedAction, Outcome, Place,
    ViewSettings, WindowPlace,
};
use rw_link::discover::{self, FoundPc};
use rw_proto::{
    Command, LookCommand, MessageId, MonitorChoice, PublicKey, Reply, Role, StreamId, WallOptions,
};
use rw_store::{file_name, save_new};
use rw_student::DEFAULT_PORT;
use slint::{
    ComponentHandle, Global, Image, Model, ModelRc, SharedString, Timer, TimerMode, VecModel,
    language::ColorScheme,
};
use tokio::{runtime::Handle, sync::mpsc::UnboundedReceiver};

use crate::{
    camera::CameraWork,
    equipment::EquipmentWork,
    events::EventsWork,
    files::{AskWhich, FileWork},
    look::Look,
    own_screen::OwnScreen,
    pictures::{CLOSE_UP, Pictures, Signals, WALL},
    programs::ProgramList,
    recording::{KeepKey, RecordWork},
    reports::Reports,
    room::{Area, Filter, Metrics, Room, parse_group},
    roster::Plan,
    rules::RulesWork,
    share::OnShow,
    storage::{KeepSecret, StorageWork},
    system::SystemWork,
    talk::Talk,
    teachers::{SignedIn, TeacherWork},
    terminal::CommandLines,
    ui::{
        DeskView, FoundPc as FoundView, LogRow, LookWindow, MainWindow, NeedView, SettingsView,
        SheetKind, Theme,
    },
    voice::VoiceWork,
};

/// Scrolling and zooming settle for this long before pictures are asked for.
const VIEW_PAUSE: Duration = Duration::from_millis(200);
pub(crate) const TOAST_TIME: Duration = Duration::from_secs(5);
/// Failures come in together when a whole class is asked. They are told as one.
const FAILURE_PAUSE: Duration = Duration::from_millis(300);
const SEARCH_TIME: Duration = Duration::from_secs(2);
const LOG_ROWS: usize = 500;
/// How large the main window opens, in logical pixels.
const USUAL_SIZE: (f32, f32) = (1280.0, 800.0);
/// Picture widths on the board. Going up in steps means that zooming a little
/// doesn't restart every picture.
const PICTURE_STEPS: [u16; 6] = [160, 240, 320, 480, 720, 960];
const DEFAULT_LISTEN_PORT: u16 = 47801;

type Task = Box<dyn FnOnce(&Rc<App>) + Send>;

/// Reacts to the main window:
/// `on!(self, on_name(arguments) => |app| what to do)`
macro_rules! on {
    ($self:ident, $name:ident($($argument:ident),*) => |$app:ident| $body:expr) => {
        $self.window.$name({
            let app = std::rc::Rc::downgrade($self);
            move |$($argument),*| {
                if let Some($app) = app.upgrade() {
                    $body;
                }
            }
        });
    };
}
pub(crate) use on;

/// Brings work from other threads to the interface thread.
#[derive(Clone)]
pub struct Mailbox {
    tasks: Arc<Mutex<Vec<Task>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Mailbox {
    /// `wake` is called from any thread when there is something to do. It has to
    /// see to it that [`App::pump`] runs on the interface thread.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self { tasks: Arc::default(), wake: Arc::new(wake) }
    }

    pub fn post(&self, task: impl FnOnce(&Rc<App>) + Send + 'static) {
        let is_first = {
            let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
            tasks.push(Box::new(task));
            tasks.len() == 1
        };
        if is_first {
            (self.wake)();
        }
    }

    /// Lets the picture threads reach the app. They only get the mailbox: if they
    /// held the console, and the console them, neither could ever end.
    pub fn signals(&self) -> Signals {
        let (ready, refresh) = (self.clone(), self.clone());
        Signals {
            ready: Box::new(move || ready.post(|app| app.show_pictures())),
            refresh: Box::new(move |pc, stream| {
                refresh.post(move |app| {
                    app.console.send(&pc, &Command::Look(LookCommand::Refresh(stream)));
                });
            }),
        }
    }

    fn take(&self) -> Vec<Task> {
        std::mem::take(&mut *self.tasks.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Asks the person where to save a file, and suggests a name for it. Calls back from
/// any thread, with `None` if they changed their mind.
pub type AskWhere = Box<dyn Fn(NewFile, String, Box<dyn FnOnce(Option<PathBuf>) + Send>)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewFile {
    /// Adds student PCs to this console.
    Enrolment,
    /// Text with programs or websites.
    List,
    /// A table with names and groups.
    Names,
    /// A table with the hardware of all PCs.
    Equipment,
    /// A copy of a recording that every player opens.
    Film,
    /// The same of a conversation.
    Voices,
    /// A report for Excel and its relatives.
    Workbook,
    /// A report that any program with tables reads.
    Csv,
}

/// Puts a window that is about to open where all of it can be seen: where it was
/// before, or else in the middle of the screen in this logical size.
pub type PlaceWindow = Box<dyn Fn(&slint::Window, (f32, f32), Option<WindowPlace>)>;

/// Brings a window that is already open to the front, to be worked with.
pub type RaiseWindow = Box<dyn Fn(&slint::Window)>;

/// Puts text on this PC's clipboard.
pub type CopyText = Box<dyn Fn(&str) -> Result<(), String>>;

/// What the app needs from the PC it runs on, so that tests can stand in.
pub struct Surroundings {
    pub place_window: PlaceWindow,
    pub raise: RaiseWindow,
    pub ask_where: AskWhere,
    pub ask_which: AskWhich,
    /// Where to look for PCs: usually every network's broadcast address.
    pub search_targets: Box<dyn Fn() -> Vec<SocketAddr>>,
    /// The names and addresses under which student PCs can reach this one.
    pub own_addresses: Box<dyn Fn() -> Vec<String>>,
    /// Where saved pictures go unless the settings say otherwise.
    pub picture_folder: PathBuf,
    pub documents: PathBuf,
    pub show_folder: ShowFolder,
    pub copy: CopyText,
    /// The text that was copied last on this PC. Empty if there is none.
    pub paste: Box<dyn Fn() -> Result<String, String>>,
    /// What the class sees when the teacher shows their own screen.
    pub screen: Box<dyn OwnScreen>,
    /// Keeps the key of a new password for recordings.
    pub keep_key: KeepKey,
    /// Keeps a password for the storage, or the address that hears about events.
    pub keep_secret: KeepSecret,
    /// Whether this PC can play H.264.
    pub plays_video: Box<dyn Fn() -> bool>,
    /// Makes itself heard when something has gone missing.
    pub sound_alarm: Box<dyn Fn()>,
    /// Who is signed in, and the others who can. `None` in the practice class.
    pub teacher: Option<SignedIn>,
    /// Opens another console with a made-up class. `None` in that console.
    pub open_practice: Option<OpenPractice>,
    pub zone: TimeZone,
}

/// Shows a folder the way Windows does.
pub type ShowFolder = Box<dyn Fn(&Path) -> Result<(), String>>;

pub type OpenPractice = Box<dyn Fn() -> std::io::Result<()>>;

/// How "Fit everyone" came out, and for how much space. The desks follow the
/// window's size until the teacher zooms.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fitted {
    tile: f32,
    space: (f32, f32),
}

pub struct App {
    pub(crate) window: MainWindow,
    pub(crate) console: ConsoleHandle,
    pub(crate) mailbox: Mailbox,
    pub(crate) room: RefCell<Room>,
    look: RefCell<Option<Look>>,
    pictures: Pictures,
    pub(crate) around: Surroundings,
    pub(crate) runtime: Handle,

    images: RefCell<HashMap<PublicKey, Image>>,
    /// The board pictures asked for right now.
    walls: RefCell<HashMap<PublicKey, WallOptions>>,
    /// PCs that have been seen connected, to greet only new ones.
    known: RefCell<HashSet<PublicKey>>,
    group_choices: RefCell<Vec<Vec<String>>>,
    desks: Rc<VecModel<DeskView>>,
    needs: Rc<VecModel<NeedView>>,
    was_minimized: Cell<bool>,
    fitted: Cell<Option<Fitted>>,

    pub(crate) talk: RefCell<Talk>,
    /// The message or question whose dialog is open.
    pub(crate) opened: Cell<Option<MessageId>>,
    pub(crate) last_message: Cell<u64>,
    pub(crate) on_show: OnShow,
    pub(crate) voice: VoiceWork,
    pub(crate) cameras: CameraWork,
    /// What runs on the PCs that the dialog about programs is about.
    pub(crate) programs: RefCell<ProgramList>,
    pub(crate) files: FileWork,
    pub(crate) rules: RulesWork,
    pub(crate) recording: RecordWork,
    pub(crate) storage: StorageWork,
    pub(crate) events: EventsWork,
    pub(crate) reports: Reports,
    pub(crate) command_lines: CommandLines,
    /// Which PCs didn't do something a moment ago, and why.
    failures: RefCell<Vec<(PublicKey, String)>>,
    /// What the list with names on show would change.
    pub(crate) names: RefCell<Plan>,
    pub(crate) equipment: EquipmentWork,
    pub(crate) system: SystemWork,
    pub(crate) teachers: TeacherWork,

    view_timer: Timer,
    toast_timer: Timer,
    failure_timer: Timer,
    clock_timer: Timer,
}

impl App {
    /// Fills the main window and starts reacting. It isn't shown yet.
    pub fn start(
        console: ConsoleHandle,
        mut events: UnboundedReceiver<ConsoleEvent>,
        pictures: Pictures,
        mailbox: Mailbox,
        around: Surroundings,
        runtime: Handle,
    ) -> Result<Rc<Self>, slint::PlatformError> {
        let forward = mailbox.clone();
        runtime.spawn(async move {
            while let Some(event) = events.recv().await {
                forward.post(move |app| app.event(&event));
            }
        });
        let app = Rc::new(Self {
            window: MainWindow::new()?,
            console,
            mailbox,
            room: RefCell::default(),
            look: RefCell::default(),
            names: RefCell::default(),
            equipment: EquipmentWork::default(),
            system: SystemWork::default(),
            teachers: TeacherWork::default(),
            pictures,
            around,
            runtime,
            images: RefCell::default(),
            walls: RefCell::default(),
            known: RefCell::default(),
            group_choices: RefCell::default(),
            desks: Rc::default(),
            needs: Rc::default(),
            was_minimized: Cell::new(false),
            fitted: Cell::default(),
            talk: RefCell::default(),
            opened: Cell::default(),
            last_message: Cell::default(),
            on_show: OnShow::default(),
            voice: VoiceWork::default(),
            cameras: CameraWork::default(),
            programs: RefCell::default(),
            files: FileWork::default(),
            rules: RulesWork::default(),
            recording: RecordWork::default(),
            storage: StorageWork::default(),
            events: EventsWork::default(),
            reports: Reports::default(),
            command_lines: CommandLines::default(),
            failures: RefCell::default(),
            view_timer: Timer::default(),
            toast_timer: Timer::default(),
            failure_timer: Timer::default(),
            clock_timer: Timer::default(),
        });
        app.set_up();
        let before = app.console.settings().view.window;
        (app.around.place_window)(app.window.window(), USUAL_SIZE, before);
        Ok(app)
    }

    pub fn window(&self) -> &MainWindow {
        &self.window
    }

    /// Runs whatever has come in from other threads.
    pub fn pump(self: &Rc<Self>) {
        for task in self.mailbox.take() {
            task(self);
        }
    }

    fn set_up(self: &Rc<Self>) {
        let settings = self.console.settings();
        let window = &self.window;
        window.set_desks(ModelRc::from(self.desks.clone()));
        window.set_needs(ModelRc::from(self.needs.clone()));
        window.set_version(env!("CARGO_PKG_VERSION").into());
        window.set_fingerprint(rw_link::fingerprint(&self.console.public_key()).into());
        window.set_practice(self.around.open_practice.is_none());
        window.set_grid(settings.view.grid);
        window.set_side_panel(settings.view.side_panel);
        window.set_tile(settings.view.tile);
        if self.around.open_practice.is_none() {
            // The practice class starts with everyone in view.
            self.fitted.set(Some(Fitted { tile: settings.view.tile, space: (0.0, 0.0) }));
        }
        self.apply_colours(settings.view.colours);
        self.known.borrow_mut().extend(settings.pcs.iter().map(|pc| pc.key));
        self.connect_callbacks();
        self.connect_lesson();
        self.connect_share();
        self.connect_voice();
        self.connect_cameras();
        self.connect_run();
        self.connect_files();
        self.connect_rules();
        self.connect_recording();
        self.connect_storage();
        self.connect_events();
        self.connect_reports();
        self.connect_roster();
        self.connect_equipment();
        self.connect_system();
        self.connect_teachers();
        self.connect_command_lines();
        {
            let mut room = self.room.borrow_mut();
            room.set_grid(settings.view.grid);
            room.sync(&settings);
        }
        self.mark_missing();
        self.equipment_so_far();
        self.recording_changed();
        self.tick();
        let app = Rc::downgrade(self);
        self.clock_timer.start(TimerMode::Repeated, Duration::from_secs(1), move || {
            if let Some(app) = app.upgrade() {
                app.tick();
            }
        });
    }

    fn connect_callbacks(self: &Rc<Self>) {
        on!(self, on_desk_pressed(id, control, shift) => |app| app.desk_pressed(id, control, shift));
        on!(self, on_desk_chosen_for_menu(id) => |app| app.with_desk(id, Room::choose_for_menu));
        on!(self, on_desk_opened(id) => |app| {
            app.with_desk(id, Room::choose_only);
            app.look_at_chosen();
        });
        on!(self, on_desk_moved(_id, dx, dy) => |app| app.desks_moved(dx, dy));
        on!(self, on_band_selected(left, top, right, bottom, add) => |app| {
            let at = app.metrics();
            app.change_room(|room| room.choose_inside(Area { left, top, right, bottom }, add, &at));
        });
        on!(self, on_key_moved(direction, extend) => |app| {
            let at = app.metrics();
            let place = app.change_room(|room| room.step(direction, extend, &at));
            if let Some(place) = place {
                app.window.invoke_reveal(place.left, place.top, place.right, place.bottom);
                app.view_changed();
            }
        });
        on!(self, on_toggle_current() => |app| app.change_room(Room::toggle_current));
        on!(self, on_open_current() => |app| {
            let current = app.room.borrow().current();
            if let Some(key) = current {
                app.change_room(|room| room.choose_only(key));
                app.look_at_chosen();
            }
        });
        on!(self, on_select_all() => |app| app.change_room(Room::choose_all));
        on!(self, on_select_none() => |app| app.change_room(Room::choose_none));
        on!(self, on_need_chosen(id) => |app| app.with_desk(id, Room::choose_only));
        on!(self, on_view_changed() => |app| app.view_changed());
        on!(self, on_filter_changed() => |app| app.filter_changed());
        on!(self, on_fit() => |app| app.fit());
        on!(self, on_look() => |app| app.look_at_chosen());
        on!(self, on_save_picture() => |app| {
            let chosen = app.room.borrow().chosen_online();
            app.save_pictures(chosen, app.board_monitor());
        });
        on!(self, on_refresh() => |app| app.refresh());
        on!(self, on_pause_changed(paused) => |app| {
            app.change_room(|room| room.set_paused(paused));
            app.update_walls();
        });
        on!(self, on_sheet_opening(kind) => |app| app.sheet_opening(kind));
        on!(self, on_rename(name) => |app| app.rename(&name));
        on!(self, on_regroup(group) => |app| app.regroup(&group));
        on!(self, on_remove() => |app| app.remove_chosen());
        on!(self, on_tidy_plan() => |app| {
            let places = app.change_room(Room::tidy);
            app.save_places(&places);
        });
        on!(self, on_save_settings(settings) => |app| app.save_settings(&settings));
        on!(self, on_create_file(role, hours, pages, cameras) => |app| {
            app.create_file(role, hours, pages, cameras);
        });
        on!(self, on_add_address(address) => |app| app.add_address(&address));
        on!(self, on_search_network() => |app| {
            let targets = (app.around.search_targets)();
            app.search(targets);
        });
        on!(self, on_open_practice() => |app| {
            if let Some(Err(error)) = app.around.open_practice.as_ref().map(|open| open()) {
                app.tell("The practice class didn't start", &format!("The reason: {error}."));
            }
        });
        on!(self, on_quit() => |app| {
            if app.may_close() {
                app.leave();
            }
        });
        on!(self, on_quit_anyway() => |app| app.leave());
    }

    pub(crate) fn leave(&self) {
        self.remember_view();
        let _ = self.window.hide();
        let _ = slint::quit_event_loop();
    }

    // ---- The board

    fn metrics(&self) -> Metrics {
        let window = &self.window;
        Metrics {
            grid: window.get_grid(),
            columns: usize::try_from(window.get_columns()).unwrap_or(1).max(1),
            tile: window.get_tile(),
            step_x: window.get_step_x(),
            step_y: window.get_step_y(),
            margin: window.get_board_margin(),
            head: window.get_board_head(),
            width: window.get_visible_width(),
            height: window.get_visible_height(),
            scroll_x: window.get_scroll_x(),
            scroll_y: window.get_scroll_y(),
        }
    }

    /// Changes the room and shows the result.
    fn change_room<T>(&self, change: impl FnOnce(&mut Room) -> T) -> T {
        let result = change(&mut self.room.borrow_mut());
        self.redraw();
        result
    }

    fn with_desk(&self, id: i32, change: impl FnOnce(&mut Room, PublicKey)) {
        let key = self.room.borrow().key_of(id);
        if let Some(key) = key {
            self.change_room(|room| change(room, key));
        }
    }

    fn desk_pressed(&self, id: i32, control: bool, shift: bool) {
        let at = self.metrics();
        // While arranging, pressing a chosen desk may start dragging all of them.
        let keep = self.window.get_arranging();
        self.with_desk(id, |room, key| room.press(key, control, shift, keep, &at));
    }

    fn desks_moved(&self, dx: f32, dy: f32) {
        let places = self.change_room(|room| room.move_chosen(dx, dy));
        self.save_places(&places);
    }

    fn save_places(&self, places: &[(PublicKey, Place)]) {
        self.change_settings(|settings| {
            for pc in &mut settings.pcs {
                if let Some((_, place)) = places.iter().find(|(key, _)| *key == pc.key) {
                    pc.place = Some(*place);
                }
            }
        });
        self.view_changed();
    }

    /// New pictures come in many times a second and change nothing else.
    fn show_desks(&self, room: &Room, now: Timestamp) {
        let images = self.images.borrow();
        let picture = |key: &PublicKey| images.get(key).cloned().unwrap_or_default();
        let face = |key: &PublicKey| self.face(key);
        show(&self.desks, room.views(now, &self.around.zone, picture, face));
    }

    pub(crate) fn redraw(&self) {
        let room = self.room.borrow();
        let (now, zone) = (Timestamp::now(), &self.around.zone);
        self.show_desks(&room, now);
        show(&self.needs, room.needs(now, zone));
        self.show_audience(&room, now);
        self.show_share(&room);
        self.show_voice(&room);
        self.show_cameras(&room);
        self.show_leaving(&room, now);
        self.show_recording(&room);

        let window = &self.window;
        window.set_can_command(self.may_command().is_some());
        let connected = format!("{} of {} connected", room.online_count(), room.count());
        window.set_known_pcs(room.count() as i32);
        window.set_selection(room.selection(now, zone));
        let (width, height) = room.plan_size();
        window.set_plan_width(width);
        window.set_plan_height(height);
        window.set_connected(connected.as_str().into());

        let groups = room.groups();
        let group = {
            let choices = self.group_choices.borrow();
            let index = usize::try_from(window.get_group_filter()).unwrap_or(0);
            index.checked_sub(1).and_then(|index| choices.get(index)).cloned()
        };
        window.set_class_title(match &group {
            _ if room.count() == 0 => "No PCs yet".into(),
            Some(group) => group.join(" / ").into(),
            None => "Everyone".into(),
        });
        window.set_class_subtitle(if room.count() == 0 {
            SharedString::new()
        } else {
            connected.into()
        });
        if *self.group_choices.borrow() != groups {
            let names: Vec<SharedString> = groups.iter().map(|g| g.join(" / ").into()).collect();
            let everyone = std::iter::once(SharedString::from("Everyone"));
            window.set_group_filters(list(everyone.chain(names.iter().cloned()).collect()));
            window.set_groups(list(names));
            // The chosen group may have moved in the list, or gone.
            let index = group.and_then(|group| groups.iter().position(|other| *other == group));
            window.set_group_filter(index.map_or(0, |index| index as i32 + 1));
            let gone = index.is_none();
            *self.group_choices.borrow_mut() = groups;
            drop(room);
            if gone {
                self.filter_changed();
            }
        }
    }

    fn filter_changed(&self) {
        let index = usize::try_from(self.window.get_group_filter()).unwrap_or(0);
        let choice = index.checked_sub(1);
        let filter = Filter {
            group: choice.and_then(|index| self.group_choices.borrow().get(index).cloned()),
            search: self.window.get_search().into(),
            only_connected: self.window.get_only_connected(),
        };
        self.change_room(|room| room.set_filter(filter));
        self.view_changed();
    }

    fn fit(&self) {
        let at = self.metrics();
        let tile = self.room.borrow().fit(&at);
        self.window.set_tile(tile);
        self.fitted.set(Some(Fitted { tile, space: (at.width, at.height) }));
        self.view_changed();
    }

    /// The board was scrolled, zoomed or laid out in another way.
    fn view_changed(&self) {
        let at = self.metrics();
        if let Some(fitted) = self.fitted.get() {
            if fitted.tile != at.tile {
                self.fitted.set(None);
            } else if at.width > 0.0 && fitted.space != (at.width, at.height) {
                return self.fit();
            }
        }
        let grid = self.window.get_grid();
        self.change_room(|room| room.set_grid(grid));
        let mailbox = self.mailbox.clone();
        self.view_timer.start(TimerMode::SingleShot, VIEW_PAUSE, move || {
            mailbox.post(|app| app.update_walls());
        });
    }

    fn board_monitor(&self) -> MonitorChoice {
        if self.console.settings().view.all_monitors {
            MonitorChoice::All
        } else {
            MonitorChoice::Primary
        }
    }

    /// Asks for pictures of the desks on screen, and only those.
    fn update_walls(&self) {
        let window = &self.window;
        let at = self.metrics();
        let hidden =
            window.get_paused() || window.window().is_minimized() || window.get_desks_compact();
        let mut wanted = HashMap::new();
        if !hidden {
            let options = wall_options(
                &self.console.settings().view,
                at.tile,
                window.window().scale_factor(),
            );
            let room = self.room.borrow();
            wanted.extend(room.in_view(&at).into_iter().map(|key| (key, options)));
        }
        let mut walls = self.walls.borrow_mut();
        for key in walls.keys().filter(|key| !wanted.contains_key(key)) {
            self.console.set_wall(key, None);
        }
        for (key, options) in &wanted {
            if walls.get(key) != Some(options) {
                self.console.set_wall(key, Some(*options));
            }
        }
        *walls = wanted;
    }

    fn refresh(&self) {
        for key in self.walls.borrow().keys() {
            self.console.send(key, &Command::Look(LookCommand::Refresh(WALL)));
        }
    }

    fn show_pictures(self: &Rc<Self>) {
        let (mut has_changed, mut is_first) = (false, false);
        for ((pc, stream), shown) in self.pictures.take() {
            if stream == CLOSE_UP {
                self.with_look(|look| look.show(pc, shown));
            } else if stream == CAMERA {
                if self.show_face(pc, shown) {
                    self.with_look(|look| look.show_face(self, pc));
                    has_changed = true;
                }
            } else if let Some(picture) = shown.picture {
                self.images.borrow_mut().insert(pc, Image::from_rgba8(picture));
                is_first |= self.room.borrow_mut().set_has_picture(&pc, true);
                has_changed = true;
            }
        }
        if is_first {
            self.redraw();
        } else if has_changed {
            self.show_desks(&self.room.borrow(), Timestamp::now());
        }
    }

    // ---- What happens on the network

    pub fn event(self: &Rc<Self>, event: &ConsoleEvent) {
        match event {
            ConsoleEvent::PcChanged(pc) => {
                let settings = self.console.settings();
                self.room.borrow_mut().sync(&settings);
                if let Some(joined) = settings.pc(pc)
                    && self.known.borrow_mut().insert(*pc)
                {
                    self.toast(&format!("{} has joined", joined.label()));
                }
                self.view_changed();
            }
            ConsoleEvent::Refused { name } => {
                self.toast(&format!("{name} tried to connect, but it isn't enrolled here"));
            }
            ConsoleEvent::NotListening { reason } => self.tell(
                "Student PCs can't connect to this console",
                &format!(
                    "The console still connects to PCs it can reach. Change the port in the \
                     settings if this keeps happening. The reason: {reason}."
                ),
            ),
            ConsoleEvent::Link { pc, state, connection } => {
                let online = *state == LinkState::Online;
                self.pictures.link(*pc, *connection, online);
                if !online {
                    self.images.borrow_mut().remove(pc);
                }
                // It may have heard by now what was kept for it.
                self.sync_orders();
                self.change_room(|room| room.apply(event, Timestamp::now()));
                self.with_look(|look| look.link_changed(self, *pc, *state));
                self.command_link_changed(*pc, *state);
                self.show_pictures();
            }
            ConsoleEvent::Closed { .. } | ConsoleEvent::Answered { .. } => self.talk_event(event),
            ConsoleEvent::Failed { pc, reason, .. } => self.note_failure(*pc, reason),
            ConsoleEvent::Status { .. }
            | ConsoleEvent::Hand { .. }
            | ConsoleEvent::Rules { .. }
            | ConsoleEvent::Blocked { .. } => {
                self.change_room(|room| room.apply(event, Timestamp::now()));
            }
            ConsoleEvent::Power { pc, state } => {
                self.power_changed(*pc, state);
                self.change_room(|room| room.apply(event, Timestamp::now()));
            }
            ConsoleEvent::ShareChanged => self.share_changed(),
            ConsoleEvent::VoiceChanged => self.voice_changed(),
            ConsoleEvent::CallEnded { pc, why } => self.call_ended(pc, why),
            ConsoleEvent::CamerasChanged => self.cameras_changed(),
            ConsoleEvent::CameraEnded { pc, why } => self.camera_ended(*pc, why.clone()),
            ConsoleEvent::RecordingChanged => self.recording_changed(),
            ConsoleEvent::SendingChanged => self.sending_changed(),
            ConsoleEvent::FeedChanged => self.feed_changed(),
            ConsoleEvent::UsageChanged => return self.usage_changed(),
            ConsoleEvent::Equipment { pc, lost } => self.equipment_changed(*pc, lost),
            // These come in many times a second while files are on their way.
            ConsoleEvent::TransferChanged => return self.transfers_changed(),
            // These come in one after the other while a pointer moves.
            ConsoleEvent::SharedInput { pc, event } => return self.guest_input(*pc, *event),
            // And these while a program writes.
            ConsoleEvent::Terminal { pc, event } => return self.command_line_event(*pc, event),
        }
        self.with_look(|look| look.describe(self));
        self.describe_command_lines();
    }

    /// Asks several PCs for the same thing at once. `then` learns what each says.
    pub(crate) fn gather(
        &self,
        pcs: &[PublicKey],
        command: &Command,
        then: impl FnOnce(&Rc<Self>, Vec<(PublicKey, Result<Reply, String>)>) + Send + 'static,
    ) {
        let ask = |pc: &PublicKey| self.runtime.spawn(self.console.request(pc, command.clone()));
        let answers: Vec<_> = pcs.iter().map(|pc| (*pc, ask(pc))).collect();
        let work = async move {
            let mut heard = Vec::new();
            for (pc, answer) in answers {
                if let Ok(answer) = answer.await {
                    heard.push((pc, answer.map_err(|error| error.to_string())));
                }
            }
            heard
        };
        self.run(work, then);
    }

    /// The same if only success matters. `then` learns whose PC didn't do it, and
    /// why.
    pub(crate) fn ask_each(
        &self,
        pcs: &[PublicKey],
        command: &Command,
        then: impl FnOnce(&Rc<Self>, Vec<(String, String)>) + Send + 'static,
    ) {
        self.gather(pcs, command, |app, answers| {
            let failed = {
                let room = app.room.borrow();
                let named = |(pc, answer): (PublicKey, Result<Reply, String>)| {
                    Some((room.label(&pc), answer.err()?))
                };
                answers.into_iter().filter_map(named).collect()
            };
            then(app, failed);
        });
    }

    pub(crate) fn note_failure(&self, pc: PublicKey, reason: &str) {
        self.failures.borrow_mut().push((pc, reason.to_owned()));
        let mailbox = self.mailbox.clone();
        self.failure_timer.start(TimerMode::SingleShot, FAILURE_PAUSE, move || {
            mailbox.post(|app| {
                let failures = app.failures.take();
                let named: Vec<(String, String)> = {
                    let room = app.room.borrow();
                    failures.into_iter().map(|(pc, reason)| (room.label(&pc), reason)).collect()
                };
                app.toast(&not_done(&named));
            });
        });
    }

    /// Once a second.
    fn tick(&self) {
        let now = Timestamp::now();
        let at = now.to_zoned_datetime(self.around.zone.clone());
        let clock: SharedString = at.strftime("%H:%M").to_string().into();
        let is_next_minute = self.window.get_clock() != clock;
        self.window.set_clock(clock);
        // "Hand up for 3 minutes" follows the clock, and countdowns every second.
        if is_next_minute || self.room.borrow().is_counting(now) {
            self.redraw();
        }
        let seconds = self.console.settings().view.picture_seconds;
        self.window.set_pace(match seconds {
            0 | 1 => "New picture every second".into(),
            seconds => format!("New picture every {seconds} seconds").into(),
        });
        let minimized = self.window.window().is_minimized();
        if self.was_minimized.replace(minimized) != minimized {
            self.update_walls();
        }
        self.with_look(Look::tick);
        self.recordings_tick();
        self.events_tick();
        self.voice_tick();
        self.keep_share_in_place();
    }

    // ---- Looking closely

    pub(crate) fn look_at_chosen(self: &Rc<Self>) {
        let first = self.room.borrow().chosen_online().first().copied();
        if let Some(pc) = first {
            self.look_at(pc);
        }
    }

    pub(crate) fn look_at(self: &Rc<Self>, pc: PublicKey) {
        let opened = match &*self.look.borrow() {
            Some(look) => {
                look.go_to(self, pc);
                None
            }
            None => Some(Look::open(self, pc)),
        };
        match opened {
            None => {}
            Some(Ok(look)) => {
                *self.look.borrow_mut() = Some(look);
                self.keep_share_in_place();
            }
            Some(Err(error)) => {
                self.tell("The window could not be opened", &format!("The reason: {error}."));
            }
        }
    }

    pub(crate) fn look_at_neighbour(self: &Rc<Self>, forward: bool) {
        let neighbour = self.look.borrow().as_ref().and_then(|look| {
            let others = self.room.borrow().online();
            let position = others.iter().position(|other| *other == look.pc())?;
            let next = if forward { position + 1 } else { position.checked_sub(1)? };
            others.get(next).copied()
        });
        if let Some(pc) = neighbour {
            self.look_at(pc);
        }
    }

    /// Does something with the close-up window if it is open.
    pub(crate) fn with_look(&self, action: impl FnOnce(&Look)) {
        if let Some(look) = self.look.borrow().as_ref().filter(|look| look.is_open()) {
            action(look);
        }
    }

    /// The close-up window, if it is open.
    pub fn look_window(&self) -> Option<LookWindow> {
        self.look.borrow().as_ref().filter(|look| look.is_open()).map(Look::window)
    }

    /// The close-up window, also if it is only waiting to be used again.
    pub(crate) fn any_look_window(&self) -> Option<LookWindow> {
        self.look.borrow().as_ref().map(Look::window)
    }

    pub(crate) fn save_pictures(self: &Rc<Self>, pcs: Vec<PublicKey>, monitor: MonitorChoice) {
        if pcs.is_empty() {
            return;
        }
        let folder = self.console.settings().view.picture_folder;
        let folder = folder.unwrap_or_else(|| self.around.picture_folder.clone());
        let now = Timestamp::now().to_zoned_datetime(self.around.zone.clone());
        let time = now.strftime("%Y-%m-%d %H.%M.%S").to_string();
        let named: Vec<(PublicKey, String)> = {
            let room = self.room.borrow();
            pcs.into_iter().map(|pc| (pc, room.label(&pc))).collect()
        };
        let console = self.console.clone();
        let work = async move {
            let saves = named.into_iter().map(|(pc, label)| {
                let path = folder.join(format!("{} {time}.jpg", file_name(&label)));
                let console = console.clone();
                tokio::spawn(async move {
                    let command = Command::Look(LookCommand::Snapshot(monitor));
                    let result = match console.request(&pc, command).await {
                        Ok(Reply::Snapshot(jpeg)) => {
                            let save = move || save_new(&path, &jpeg);
                            let saved = tokio::task::spawn_blocking(save).await;
                            let saved = saved.map_err(std::io::Error::other).flatten();
                            saved.map(drop).map_err(|error| error.to_string())
                        }
                        Ok(_) => Err("no picture came back".to_owned()),
                        Err(error) => Err(error.to_string()),
                    };
                    (label, result)
                })
            });
            let mut outcomes = Vec::new();
            // They all start at once and are only collected in turn.
            for save in saves.collect::<Vec<_>>() {
                outcomes.extend(save.await);
            }
            (folder, outcomes)
        };
        self.run(work, |app, (folder, outcomes)| {
            app.toast(&saved_message(&folder, &outcomes));
        });
    }

    // ---- Dialogs

    fn sheet_opening(self: &Rc<Self>, kind: SheetKind) {
        let window = &self.window;
        window.set_problem(SharedString::new());
        match kind {
            SheetKind::AddPcs => {
                window.set_saved_to(SharedString::new());
                window.set_found(list(Vec::new()));
            }
            SheetKind::Rename | SheetKind::Remove => {
                let settings = self.console.settings();
                let chosen = self.room.borrow().chosen();
                let pc = chosen.first().and_then(|key| settings.pc(key));
                let name = pc.map(|pc| pc.name.as_str()).unwrap_or_default();
                let nickname = pc.and_then(|pc| pc.nickname.as_deref()).unwrap_or_default();
                window.set_chosen_pc_name(name.into());
                window.set_chosen_name(nickname.into());
            }
            SheetKind::Settings => {
                let settings = self.console.settings();
                let port = settings.listen_port.unwrap_or(DEFAULT_LISTEN_PORT);
                window.set_settings(SettingsView {
                    display_name: settings.display_name.into(),
                    school: settings.school.into(),
                    listen: settings.listen_port.is_some(),
                    port: port.to_string().into(),
                    theme: settings.view.colours as i32,
                    picture_seconds: settings.view.picture_seconds as i32,
                    quality: i32::from(settings.view.quality),
                    all_monitors: settings.view.all_monitors,
                });
            }
            SheetKind::ActionLog => self.fill_action_log(),
            SheetKind::EyesUp | SheetKind::Write | SheetKind::Ask | SheetKind::Keys => {
                self.lesson_sheet_opening();
            }
            SheetKind::Share => self.share_sheet_opening(false),
            SheetKind::ShareTheirs => self.share_sheet_opening(true),
            SheetKind::Open | SheetKind::Programs | SheetKind::Sound | SheetKind::Power => {
                self.run_sheet_opening(kind);
            }
            SheetKind::HandOut | SheetKind::Collect => self.files_sheet_opening(kind),
            SheetKind::Rules | SheetKind::MoreTime => self.rules_sheet_opening(kind),
            SheetKind::Recordings | SheetKind::RecordSettings => {
                self.recording_sheet_opening(kind);
            }
            SheetKind::Storage => self.storage_sheet_opening(),
            SheetKind::Events => self.events_sheet_opening(),
            SheetKind::Equipment => self.equipment_sheet_opening(),
            SheetKind::System => self.system_sheet_opening(),
            SheetKind::Teachers => self.teachers_sheet_opening(),
            SheetKind::Regroup
            | SheetKind::EditRules
            | SheetKind::Names
            | SheetKind::Transfer
            | SheetKind::StillGoing
            | SheetKind::About
            | SheetKind::Message
            | SheetKind::Sent
            | SheetKind::None => {}
        }
    }

    fn fill_action_log(&self) {
        let now = Timestamp::now();
        match self.console.actions(Timestamp::MIN, Timestamp::MAX, LOG_ROWS) {
            Ok(actions) => {
                let zone = &self.around.zone;
                let rows = actions.iter().map(|action| log_row(action, now, zone)).collect();
                self.window.set_action_log(list(rows));
            }
            Err(error) => {
                self.window.set_action_log(list(Vec::new()));
                self.toast(&format!("The action log could not be read: {error}"));
            }
        }
    }

    fn rename(&self, name: &str) {
        let chosen = self.room.borrow().chosen();
        let Some(key) = chosen.first() else { return };
        let name = name.trim();
        self.change_settings(|settings| {
            if let Some(pc) = settings.pcs.iter_mut().find(|pc| pc.key == *key) {
                pc.nickname = (!name.is_empty() && name != pc.name).then(|| name.to_owned());
            }
        });
        self.sync_room();
    }

    fn regroup(&self, group: &str) {
        let chosen: HashSet<PublicKey> = self.room.borrow().chosen().into_iter().collect();
        let group = parse_group(group);
        self.change_settings(|settings| {
            for pc in settings.pcs.iter_mut().filter(|pc| chosen.contains(&pc.key)) {
                pc.group.clone_from(&group);
            }
        });
        self.sync_room();
    }

    fn remove_chosen(&self) {
        let chosen = self.room.borrow().chosen();
        for key in &chosen {
            self.known.borrow_mut().remove(key);
            self.walls.borrow_mut().remove(key);
            self.images.borrow_mut().remove(key);
            self.pictures.forget(*key);
            self.forget_command_line(*key);
            if let Err(error) = self.console.forget(key) {
                self.not_saved(&error);
                break;
            }
        }
        self.sync_room();
    }

    pub(crate) fn sync_room(&self) {
        let settings = self.console.settings();
        self.room.borrow_mut().sync(&settings);
        self.mark_missing();
        self.view_changed();
    }

    fn save_settings(&self, new: &SettingsView) {
        let window = &self.window;
        let name = new.display_name.trim();
        if name.is_empty() {
            window.set_problem("Type your name, so students know who can see their screen.".into());
            return;
        }
        let port = match new.port.trim().parse::<u16>() {
            _ if !new.listen => None,
            Ok(port) if port > 0 => Some(port),
            _ => {
                window.set_problem("The port has to be a number from 1 to 65535.".into());
                return;
            }
        };
        let before = self.console.settings();
        if port != before.listen_port {
            let address = port.map(|port| SocketAddr::from(([0, 0, 0, 0], port)));
            if let Err(error) = self.console.listen_on(address) {
                window.set_problem(format!("{}.", capital(&error.to_string())).into());
                return;
            }
        }
        let colours = match new.theme {
            1 => Colours::Light,
            2 => Colours::Dark,
            _ => Colours::System,
        };
        let saved = self.console.change_settings(|settings| {
            name.clone_into(&mut settings.display_name);
            new.school.trim().clone_into(&mut settings.school);
            settings.listen_port = port;
            settings.view.colours = colours;
            settings.view.picture_seconds = new.picture_seconds.max(1) as u32;
            settings.view.quality = new.quality.clamp(1, 100) as u8;
            settings.view.all_monitors = new.all_monitors;
        });
        if let Err(error) = saved {
            window.set_problem(format!("The settings could not be saved: {error}.").into());
            return;
        }
        if name != before.display_name {
            self.console.reconnect();
        }
        self.apply_colours(colours);
        self.close_sheet();
        self.tick();
        self.update_walls();
    }

    fn create_file(self: &Rc<Self>, role: i32, hours: i32, pages: bool, cameras: bool) {
        self.window.set_problem(SharedString::new());
        let role = match role {
            0 => Role::Viewer,
            2 => Role::Admin,
            _ => Role::Teacher,
        };
        let school = self.console.settings().school;
        let stem = if school.trim().is_empty() { "Roomwright" } else { school.trim() };
        let mailbox = self.mailbox.clone();
        let done = move |path: Option<PathBuf>| {
            if let Some(path) = path {
                mailbox.post(move |app| app.write_file(&path, role, hours, pages, cameras));
            }
        };
        let name = format!("{}.rwenrol", file_name(stem));
        (self.around.ask_where)(NewFile::Enrolment, name, Box::new(done));
    }

    fn write_file(&self, path: &Path, role: Role, hours: i32, pages: bool, cameras: bool) {
        let addresses = match self.console.listening() {
            Some(address) => {
                let own = (self.around.own_addresses)();
                own.into_iter().map(|own| format!("{own}:{}", address.port())).collect()
            }
            None => Vec::new(),
        };
        let written = self
            .console
            .create_enrolment(role, hours.max(1) as u32, addresses)
            .map_err(anyhow::Error::from)
            .and_then(|mut file| {
                file.may_note_pages = pages;
                file.may_ask_for_camera = cameras;
                Ok(std::fs::write(path, file.to_text()?)?)
            });
        match written {
            Ok(()) => self.window.set_saved_to(path.display().to_string().into()),
            Err(error) => {
                self.window.set_problem(format!("The file could not be saved: {error}.").into());
            }
        }
    }

    fn add_address(self: &Rc<Self>, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        self.window.set_problem(SharedString::new());
        if let Some(range) = discover::parse_range(text) {
            self.search(range.into_iter().map(|ip| SocketAddr::new(ip, DEFAULT_PORT)).collect());
            return;
        }
        let (address, typed) = (with_port(text), text.to_owned());
        self.window.set_searching(true);
        let console = self.console.clone();
        self.run(async move { console.add_by_address(address).await }, move |app, result| {
            app.window.set_searching(false);
            match result {
                Ok(()) => {
                    let found = app.window.get_found();
                    let left = found.iter().filter(|pc| pc.address != typed);
                    app.window.set_found(list(left.collect()));
                }
                Err(error) => {
                    app.window.set_problem(format!("{typed} could not be added: {error}.").into())
                }
            }
        });
    }

    fn search(self: &Rc<Self>, targets: Vec<SocketAddr>) {
        self.window.set_problem(SharedString::new());
        self.window.set_found(list(Vec::new()));
        self.window.set_searching(true);
        let key = self.console.public_key();
        let work = async move { discover::search(&key, &targets, SEARCH_TIME).await };
        self.run(work, |app, result| {
            app.window.set_searching(false);
            match result {
                Ok(found) => app.show_found(&found),
                Err(error) => {
                    app.window.set_problem(format!("The search failed: {error}.").into());
                }
            }
        });
    }

    fn show_found(&self, found: &[FoundPc]) {
        let settings = self.console.settings();
        let is_new = |pc: &&FoundPc| {
            let address = pc.address.to_string();
            !settings.pcs.iter().any(|known| known.address.as_ref() == Some(&address))
        };
        let new: Vec<FoundView> = found
            .iter()
            .filter(is_new)
            .map(|pc| FoundView {
                name: pc.name.as_str().into(),
                address: pc.address.to_string().into(),
            })
            .collect();
        if new.is_empty() {
            self.window.set_problem(
                "No other PCs answered. Only PCs that have your enrolment file do. They must be \
                 switched on, and on the same network unless you type their address."
                    .into(),
            );
        }
        self.window.set_found(list(new));
    }

    // ---- Helpers

    /// Runs `work` on the async runtime and `then` back on this thread.
    pub(crate) fn run<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(&Rc<Self>, T) + Send + 'static,
    ) {
        let mailbox = self.mailbox.clone();
        self.runtime.spawn(async move {
            let result = work.await;
            mailbox.post(move |app| then(app, result));
        });
    }

    pub(crate) fn change_settings(&self, change: impl FnOnce(&mut rw_console::ConsoleSettings)) {
        if let Err(error) = self.console.change_settings(change) {
            self.not_saved(&error);
        }
    }

    fn not_saved(&self, error: &dyn std::fmt::Display) {
        self.tell(
            "Your change could not be saved",
            &format!("It works for now, but will be gone after a restart. The reason: {error}."),
        );
    }

    /// Remembers for next time how the board looks and where the window is.
    pub fn remember_view(&self) {
        let window = &self.window;
        let before = self.console.settings().view;
        let view = ViewSettings {
            grid: window.get_grid(),
            tile: window.get_tile(),
            side_panel: window.get_side_panel(),
            window: window_place(window.window(), before.window),
            ..before.clone()
        };
        if view != before {
            self.change_settings(|settings| settings.view = view);
        }
    }

    fn apply_colours(&self, colours: Colours) {
        Theme::get(&self.window).invoke_choose(scheme(colours));
        if let Some(look) = &*self.look.borrow() {
            Theme::get(&look.window()).invoke_choose(scheme(colours));
        }
        for window in self.command_lines.windows() {
            Theme::get(&window).invoke_choose(scheme(colours));
        }
        if let Some(player) = self.any_player_window() {
            Theme::get(&player).invoke_choose(scheme(colours));
        }
        if let Some(reports) = self.any_reports_window() {
            Theme::get(&reports).invoke_choose(scheme(colours));
        }
    }

    pub(crate) fn close_sheet(&self) {
        self.window.set_sheet(SheetKind::None);
        self.window.invoke_focus_board();
    }

    pub(crate) fn toast(&self, text: &str) {
        self.window.set_toast(text.into());
        let window = self.window.as_weak();
        self.toast_timer.start(TimerMode::SingleShot, TOAST_TIME, move || {
            if let Some(window) = window.upgrade() {
                window.set_toast(SharedString::new());
            }
        });
    }

    pub(crate) fn tell(&self, title: &str, text: &str) {
        self.window.set_message_title(title.into());
        self.window.set_message(text.into());
        self.window.set_sheet(SheetKind::Message);
    }
}

/// A window that fills the screen or is out of sight keeps the place that it had
/// `before`, to go back to.
fn window_place(window: &slint::Window, before: Option<WindowPlace>) -> Option<WindowPlace> {
    if window.is_minimized() || window.is_fullscreen() {
        return before;
    }
    if window.is_maximized() {
        return Some(WindowPlace { maximised: true, ..before.unwrap_or_default() });
    }
    let (corner, size) = (window.position(), window.size());
    Some(WindowPlace {
        left: corner.x,
        top: corner.y,
        width: size.width,
        height: size.height,
        maximised: false,
    })
}

pub(crate) fn scheme(colours: Colours) -> ColorScheme {
    match colours {
        Colours::System => ColorScheme::Unknown,
        Colours::Light => ColorScheme::Light,
        Colours::Dark => ColorScheme::Dark,
    }
}

pub(crate) fn list<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

/// Updates only the rows that differ, so the rest of the window isn't redrawn.
pub(crate) fn show<T: Clone + PartialEq + 'static>(model: &VecModel<T>, new: Vec<T>) {
    if model.row_count() != new.len() {
        model.set_vec(new);
        return;
    }
    for (row, item) in new.into_iter().enumerate() {
        if model.row_data(row).as_ref() != Some(&item) {
            model.set_row_data(row, item);
        }
    }
}

fn wall_options(view: &ViewSettings, tile: f32, scale: f32) -> WallOptions {
    let needed = (tile - 10.0) * scale;
    let largest = PICTURE_STEPS[PICTURE_STEPS.len() - 1];
    let width = PICTURE_STEPS.into_iter().find(|step| f32::from(*step) >= needed);
    let max_width = width.unwrap_or(largest);
    WallOptions {
        stream: WALL,
        monitor: if view.all_monitors { MonitorChoice::All } else { MonitorChoice::Primary },
        interval_ms: view.picture_seconds.max(1).saturating_mul(1000),
        max_width,
        // The shape of a tile. Tall screens then fit as well.
        max_height: max_width / 8 * 5,
        quality: view.quality,
    }
}

/// Adds the usual port unless one was typed.
fn with_port(address: &str) -> String {
    if address.parse::<Ipv6Addr>().is_ok() {
        return format!("[{address}]:{DEFAULT_PORT}");
    }
    let has_port = address
        .rsplit_once(':')
        .is_some_and(|(_, port)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));
    if has_port { address.to_owned() } else { format!("{address}:{DEFAULT_PORT}") }
}

fn saved_message(folder: &Path, outcomes: &[(String, Result<(), String>)]) -> String {
    let saved = outcomes.iter().filter(|(_, result)| result.is_ok()).count();
    let mut failed =
        outcomes.iter().filter_map(|(label, result)| Some((label, result.as_ref().err()?)));
    let pictures = if saved == 1 { "1 picture".to_owned() } else { format!("{saved} pictures") };
    match (failed.next(), failed.count()) {
        (None, _) => format!("Saved {pictures} in {}", folder.display()),
        (Some((label, reason)), 0) if saved == 0 => {
            format!("No picture of {label}: {reason}")
        }
        (Some((label, reason)), 0) => format!("Saved {pictures}. None of {label}: {reason}"),
        (Some(_), more) => format!("Saved {pictures}. {} PCs gave none", more + 1),
    }
}

/// One sentence about every PC that didn't do something, by its name and reason.
pub(crate) fn not_done(failures: &[(String, String)]) -> String {
    let mut names: Vec<&str> = failures.iter().map(|(name, _)| name.as_str()).collect();
    names.dedup();
    let who = match names.as_slice() {
        [only] => (*only).to_owned(),
        many => format!("{} PCs", many.len()),
    };
    let mut reasons = failures.iter().map(|(_, reason)| reason);
    let first = reasons.next().map(String::as_str).unwrap_or_default();
    if reasons.all(|reason| reason == first) {
        format!("It didn't work for {who}: {first}")
    } else {
        format!("It didn't work for {who}. The first reason: {first}")
    }
}

fn log_row(action: &LoggedAction, now: Timestamp, zone: &TimeZone) -> LogRow {
    let at = action.at.to_zoned_datetime(zone.clone());
    let is_today = at.date() == now.to_zoned_datetime(zone.clone()).date();
    let format = if is_today { "Today %H:%M" } else { "%-d %b %Y %H:%M" };
    let (outcome, failed) = match &action.record.outcome {
        Outcome::Done => ("Done".to_owned(), false),
        Outcome::Refused(reason) => (capital(reason), true),
    };
    LogRow {
        time: at.strftime(format).to_string().into(),
        who: action.record.actor.as_str().into(),
        pc: action.record.target.as_str().into(),
        action: match action.record.detail.as_str() {
            "" => action_in_words(&action.record.action).into(),
            detail => format!("{}: {detail}", action_in_words(&action.record.action)).into(),
        },
        outcome: outcome.into(),
        failed,
    }
}

/// What the stable names in the log mean. A name from a newer version is shown
/// as it is.
fn action_in_words(name: &str) -> &str {
    match name {
        "look.wall.start" => "Showed the screen on the board",
        "look.view.open" => "Looked at the screen",
        "look.view.close" => "Stopped looking at the screen",
        "look.snapshot" => "Saved a picture of the screen",
        "look.record.start" => "Recorded the screen",
        "look.record.stop" => "Stopped recording the screen",
        "look.record.copy" => "Saved a copy of a recording",
        "look.record.delete" => "Deleted a recording",
        "look.record.send" => "Sent a recording to the storage",
        "look.record.storage" => "Changed the storage for recordings",
        "events.change" => "Changed what other systems hear",
        "help.control.start" => "Took the mouse and keyboard",
        "help.control.end" => "Gave the mouse and keyboard back",
        "help.eyes-up" => "Eyes up",
        "help.lock" => "Locked the mouse and keyboard",
        "help.release" => "Ended eyes up and the lock",
        "help.clipboard.set" => "Sent copied text",
        "help.clipboard.get" => "Fetched copied text",
        "help.keys" => "Pressed keys",
        "talk.message" => "Sent a message",
        "talk.question" => "Asked a question",
        "talk.withdraw" => "Took a message or question away",
        "talk.lower-hand" => "Took the hand down",
        "share.show" => "Showed a screen here",
        "share.stop" => "Stopped showing a screen",
        "share.student-screen" => "Showed this screen to the class",
        "voice.speak" => "Spoke to the student",
        "voice.call" => "Called the student",
        "voice.accepted" => "The student took the call",
        "voice.declined" => "The student didn't want to talk",
        "voice.no-answer" => "The student didn't answer",
        "voice.hung-up" => "The student hung up",
        "voice.record.start" => "Recorded the conversation",
        "voice.record.stop" => "Stopped recording the conversation",
        "voice.end" => "Stopped speaking",
        "camera.ask" => "Asked for the camera",
        "camera.accepted" => "The student switched the camera on",
        "camera.declined" => "The student left the camera off",
        "camera.no-answer" => "The student didn't answer about the camera",
        "camera.switched-off" => "The student switched the camera off",
        "camera.end" => "Stopped looking through the camera",
        "run.shut-down" => "Shut the PC down",
        "run.restart" => "Restarted the PC",
        "run.sleep" => "Sent the PC to sleep",
        "run.hibernate" => "Sent the PC into hibernation",
        "run.sign-out" => "Signed the student out",
        "run.lock" => "Locked Windows",
        "run.stay-on" => "Called a countdown off",
        "run.wake" => "Woke the PC",
        "run.open" => "Opened something",
        "run.programs" => "Looked at the programs",
        "run.close" => "Closed a program",
        "run.close.force" => "Closed a program without asking",
        "run.volume" => "Set the sound",
        "run.volume.limit" => "Limited the sound",
        "run.volume.free" => "Ended the limit for the sound",
        "run.desktop" => "Minimised every window",
        "run.screensaver.start" => "Started the screensaver",
        "run.screensaver.stop" => "Ended the screensaver",
        "files.send" => "Handed out files",
        "files.find" => "Looked for files",
        "files.collect" => "Collected files",
        "files.delete" => "Deleted files",
        "terminal.open" => "Opened a command line",
        "terminal.close" => "Closed the command line",
        "rules.use" => "Set rules",
        "rules.update" => "Changed the rules",
        "rules.take-away" => "Ended the rules",
        "rules.pause" => "Paused the rules",
        "rules.resume" => "Let the rules apply again",
        "rules.more-time" => "Gave more time",
        "usage.configure" => "Chose what it notes",
        "usage.read" => "Read its notes",
        "usage.forget" => "Deleted its notes",
        "teachers.add" => "Added a teacher",
        "teachers.remove" => "Removed a teacher",
        "teachers.password" => "Changed a teacher's password",
        "equipment.add" => "Added to its equipment",
        "equipment.remove" => "Took off its equipment",
        "equipment.as-it-is" => "Accepted its equipment as it is",
        "system.report" => "Looked up what the PC has",
        other => other,
    }
}

pub(crate) fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

/// The stream numbers must differ, or a close-up would replace the board picture.
const _: () = assert!(matches!((WALL, CLOSE_UP), (StreamId(1), StreamId(2))));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_get_the_usual_port_unless_they_have_one() {
        for (typed, expected) in [
            ("LAB-07", "LAB-07:47800"),
            ("10.0.4.17", "10.0.4.17:47800"),
            ("10.0.4.17:5000", "10.0.4.17:5000"),
            ("fe80::1", "[fe80::1]:47800"),
            ("[fe80::1]:5000", "[fe80::1]:5000"),
        ] {
            assert_eq!(with_port(typed), expected);
        }
    }

    #[test]
    fn picture_sizes_go_up_in_steps() {
        let view = ViewSettings { picture_seconds: 5, ..ViewSettings::default() };
        let size = |tile, scale| {
            let options = wall_options(&view, tile, scale);
            (options.max_width, options.max_height)
        };
        assert_eq!(size(130.0, 1.0), (160, 100));
        assert_eq!(size(208.0, 1.0), size(230.0, 1.0));
        assert_eq!(size(208.0, 1.5), (320, 200));
        assert_eq!(size(480.0, 3.0), (960, 600));
        assert_eq!(wall_options(&view, 208.0, 1.0).interval_ms, 5000);
    }

    #[test]
    fn one_message_covers_every_saved_picture() {
        let folder = Path::new(r"D:\Shots");
        let ok = |name: &str| (name.to_owned(), Ok(()));
        let bad = |name: &str| (name.to_owned(), Err("nobody is signed in".to_owned()));
        assert_eq!(saved_message(folder, &[ok("A")]), r"Saved 1 picture in D:\Shots");
        assert_eq!(saved_message(folder, &[ok("A"), ok("B")]), r"Saved 2 pictures in D:\Shots");
        assert_eq!(saved_message(folder, &[bad("A")]), "No picture of A: nobody is signed in");
        assert_eq!(
            saved_message(folder, &[ok("A"), bad("B")]),
            "Saved 1 picture. None of B: nobody is signed in"
        );
        assert_eq!(
            saved_message(folder, &[ok("A"), bad("B"), bad("C")]),
            "Saved 1 picture. 2 PCs gave none"
        );
    }

    #[test]
    fn failures_are_told_in_one_sentence() {
        let failed = |name: &str, reason: &str| (name.to_owned(), reason.to_owned());
        let (viewer, nobody) = ("this needs the Teacher role", "nobody is signed in on this PC");
        assert_eq!(
            not_done(&[failed("Priya", viewer), failed("Priya", viewer)]),
            "It didn't work for Priya: this needs the Teacher role"
        );
        assert_eq!(
            not_done(&[failed("Priya", viewer), failed("Dev", viewer)]),
            "It didn't work for 2 PCs: this needs the Teacher role"
        );
        assert_eq!(
            not_done(&[failed("Priya", viewer), failed("Dev", nobody)]),
            "It didn't work for 2 PCs. The first reason: this needs the Teacher role"
        );
    }

    #[test]
    fn unknown_actions_are_shown_by_name() {
        assert_eq!(action_in_words("look.view.open"), "Looked at the screen");
        assert_eq!(action_in_words("future.thing"), "future.thing");
    }
}
