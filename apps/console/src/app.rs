//! Connects the windows to the console core.
//!
//! Everything here runs on the interface thread. Work that takes time runs on
//! the async runtime and comes back through the [`Mailbox`].

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    net::{Ipv6Addr, SocketAddr},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use jiff::{Timestamp, tz::TimeZone};
use rw_console::{
    Colours, ConsoleEvent, ConsoleHandle, LinkState, LoggedAction, Outcome, Place, ViewSettings,
};
use rw_link::discover::{self, FoundPc};
use rw_proto::{
    Command, LookCommand, MonitorChoice, PublicKey, Reply, Role, StreamId, WallOptions,
};
use rw_student::DEFAULT_PORT;
use slint::{
    ComponentHandle, Global, Image, Model, ModelRc, SharedString, Timer, TimerMode, VecModel,
    language::ColorScheme,
};
use tokio::{runtime::Handle, sync::mpsc::UnboundedReceiver};

use crate::{
    look::Look,
    pictures::{CLOSE_UP, Pictures, Signals, WALL},
    room::{Area, Filter, Metrics, Room, parse_group},
    ui::{
        DeskView, FoundPc as FoundView, LogRow, LookWindow, MainWindow, NeedView, SettingsView,
        SheetKind, Theme,
    },
};

/// Scrolling and zooming settle for this long before pictures are asked for.
const VIEW_PAUSE: Duration = Duration::from_millis(200);
const TOAST_TIME: Duration = Duration::from_secs(5);
const SEARCH_TIME: Duration = Duration::from_secs(2);
const LOG_ROWS: usize = 500;
/// Picture widths on the board. Going up in steps means that zooming a little
/// doesn't restart every picture.
const PICTURE_STEPS: [u16; 6] = [160, 240, 320, 480, 720, 960];
const DEFAULT_LISTEN_PORT: u16 = 47801;

type Task = Box<dyn FnOnce(&Rc<App>) + Send>;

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

/// Asks the person where to save a file. Calls back from any thread, with
/// `None` if they changed their mind.
pub type AskWhere = Box<dyn Fn(String, Box<dyn FnOnce(Option<PathBuf>) + Send>)>;

/// What the app needs from the PC it runs on, so that tests can stand in.
pub struct Surroundings {
    pub ask_where: AskWhere,
    /// Where to look for PCs: usually every network's broadcast address.
    pub search_targets: Box<dyn Fn() -> Vec<SocketAddr>>,
    /// The names and addresses under which student PCs can reach this one.
    pub own_addresses: Box<dyn Fn() -> Vec<String>>,
    /// Where saved pictures go unless the settings say otherwise.
    pub picture_folder: PathBuf,
    pub zone: TimeZone,
}

pub struct App {
    pub(crate) window: MainWindow,
    pub(crate) console: ConsoleHandle,
    pub(crate) mailbox: Mailbox,
    pub(crate) room: RefCell<Room>,
    look: RefCell<Option<Look>>,
    pictures: Pictures,
    around: Surroundings,
    runtime: Handle,

    images: RefCell<HashMap<PublicKey, Image>>,
    /// The board pictures asked for right now.
    walls: RefCell<HashMap<PublicKey, WallOptions>>,
    /// PCs that have been seen connected, to greet only new ones.
    known: RefCell<HashSet<PublicKey>>,
    group_choices: RefCell<Vec<Vec<String>>>,
    desks: Rc<VecModel<DeskView>>,
    needs: Rc<VecModel<NeedView>>,
    was_minimized: Cell<bool>,

    view_timer: Timer,
    toast_timer: Timer,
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
            view_timer: Timer::default(),
            toast_timer: Timer::default(),
            clock_timer: Timer::default(),
        });
        app.set_up();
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
        window.set_grid(settings.view.grid);
        window.set_side_panel(settings.view.side_panel);
        window.set_tile(settings.view.tile);
        self.apply_colours(settings.view.colours);
        self.known.borrow_mut().extend(settings.pcs.iter().map(|pc| pc.key));
        self.connect_callbacks();
        {
            let mut room = self.room.borrow_mut();
            room.set_grid(settings.view.grid);
            room.sync(&settings);
        }
        self.redraw();
        self.tick();
        let app = Rc::downgrade(self);
        self.clock_timer.start(TimerMode::Repeated, Duration::from_secs(1), move || {
            if let Some(app) = app.upgrade() {
                app.tick();
            }
        });
    }
}
