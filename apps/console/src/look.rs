//! The window that shows one student's screen, large.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use rw_console::LinkState;
use rw_proto::{Codec, Command, LookCommand, MonitorChoice, PublicKey, ScreenState, ViewOptions};
use slint::{CloseRequestResponse, ComponentHandle, Global, Image, SharedString};

use crate::{
    app::{App, list, scheme},
    pictures::{CLOSE_UP, Shown},
    ui::{DeskState, LookWindow, Theme},
};

/// How large the window opens, in logical pixels.
const USUAL_SIZE: (f32, f32) = (1120.0, 760.0);

pub struct Look {
    window: LookWindow,
    pc: Cell<PublicKey>,
    /// A closed window is kept, ready for the next time.
    is_open: Cell<bool>,
    /// What the monitor list was last filled with.
    monitors: RefCell<Vec<String>>,
    has_picture: Cell<bool>,
    pictures: Cell<u32>,
    size: Cell<(u32, u32)>,
}

impl Look {
    pub fn open(app: &Rc<App>, pc: PublicKey) -> Result<Self, slint::PlatformError> {
        let window = LookWindow::new()?;
        Theme::get(&window).invoke_choose(scheme(app.console.settings().view.colours));
        let weak = Rc::downgrade(app);
        window.window().on_close_requested(move || {
            if let Some(app) = weak.upgrade() {
                app.with_look(|look| look.close(&app));
            }
            CloseRequestResponse::HideWindow
        });
        for forward in [false, true] {
            let weak = Rc::downgrade(app);
            let go = move || {
                if let Some(app) = weak.upgrade() {
                    app.look_at_neighbour(forward);
                }
            };
            if forward { window.on_next(go) } else { window.on_previous(go) }
        }
        let weak = Rc::downgrade(app);
        window.on_options_changed(move || {
            if let Some(app) = weak.upgrade() {
                app.with_look(|look| look.ask(&app));
            }
        });
        let weak = Rc::downgrade(app);
        window.on_save_picture(move || {
            if let Some(app) = weak.upgrade() {
                app.with_look(|look| app.save_pictures(vec![look.pc.get()], look.monitor()));
            }
        });
        let look = Self {
            window,
            pc: Cell::new(pc),
            is_open: Cell::new(true),
            monitors: RefCell::default(),
            has_picture: Cell::new(false),
            pictures: Cell::new(0),
            size: Cell::new((0, 0)),
        };
        look.start(app);
        (app.around.place_window)(look.window.window(), USUAL_SIZE, None);
        look.window.show()?;
        Ok(look)
    }

    pub fn window(&self) -> LookWindow {
        self.window.clone_strong()
    }

    pub fn pc(&self) -> PublicKey {
        self.pc.get()
    }

    /// Shows another student in the same window.
    pub fn go_to(&self, app: &App, pc: PublicKey) {
        let was_open = self.is_open.replace(true);
        if was_open && pc == self.pc.get() {
            return;
        }
        if was_open {
            self.stop(app);
        }
        self.pc.set(pc);
        self.start(app);
        if let Err(error) = self.window.show() {
            tracing::error!(%error, "the close-up window could not be shown");
        }
    }

    pub fn is_open(&self) -> bool {
        self.is_open.get()
    }

    fn close(&self, app: &App) {
        self.stop(app);
        self.forget_picture();
        self.is_open.set(false);
    }

    fn start(&self, app: &App) {
        self.forget_picture();
        self.window.set_monitor(0);
        self.describe(app);
        self.ask(app);
    }

    fn stop(&self, app: &App) {
        let close = Command::Look(LookCommand::CloseView(CLOSE_UP));
        app.console.send(&self.pc.get(), &close);
    }

    fn forget_picture(&self) {
        self.has_picture.set(false);
        self.window.set_picture(Image::default());
        self.window.set_rate(SharedString::new());
        self.pictures.set(0);
    }

    /// Asks the PC for the view as it is set up now. A view that is already open
    /// is replaced.
    fn ask(&self, app: &App) {
        let (max_fps, quality, max_width, max_height) = match self.window.get_sharpness() {
            0 => (8, 55, 1280, 800),
            2 => (20, 88, 5760, 2160),
            _ => (15, 72, 1920, 1200),
        };
        let options = ViewOptions {
            stream: CLOSE_UP,
            monitor: self.monitor(),
            max_fps,
            max_width,
            max_height,
            quality,
            codec: Codec::Jpeg,
        };
        app.console.send(&self.pc.get(), &Command::Look(LookCommand::OpenView(options)));
    }

    /// The list starts with every monitor in order and ends with all of them.
    fn monitor(&self) -> MonitorChoice {
        let count = self.monitors.borrow().len();
        match usize::try_from(self.window.get_monitor()) {
            Ok(index) if count > 1 && index + 1 == count => MonitorChoice::All,
            Ok(index) if count > 1 => MonitorChoice::Index(index as u8),
            _ => MonitorChoice::Primary,
        }
    }

    pub fn link_changed(&self, app: &App, pc: PublicKey, state: LinkState) {
        if pc != self.pc.get() {
            return;
        }
        self.forget_picture();
        if state == LinkState::Online {
            self.ask(app);
        }
    }

    pub fn show(&self, pc: PublicKey, shown: Shown) {
        if pc != self.pc.get() {
            return;
        }
        if let Some(picture) = shown.picture {
            self.size.set((picture.width(), picture.height()));
            self.window.set_picture(Image::from_rgba8(picture));
            self.has_picture.set(true);
            self.pictures.set(self.pictures.get() + shown.count);
        }
        self.window.set_state(match shown.state {
            ScreenState::Live if self.has_picture.get() => DeskState::Live,
            ScreenState::Live => DeskState::Waiting,
            ScreenState::Protected => DeskState::Protected,
            ScreenState::NoUser => DeskState::Nobody,
            ScreenState::Unavailable => DeskState::Unavailable,
        });
    }

    /// Fills in everything around the picture.
    pub fn describe(&self, app: &App) {
        let pc = self.pc.get();
        let room = app.room.borrow();
        self.window.set_student(room.label(&pc).into());
        let status = room.status(&pc);
        let settings = app.console.settings();
        let name = settings.pc(&pc).map(|known| known.name.clone()).unwrap_or_default();
        let using = status.and_then(|status| status.active_app.clone());
        self.window.set_note(match using {
            Some(program) => format!("{name} · using {program}").into(),
            None => name.into(),
        });
        if !self.has_picture.get() {
            // "Live" is about the small picture on the board.
            self.window.set_state(match room.state(&pc) {
                DeskState::Live => DeskState::Waiting,
                state => state,
            });
        }

        let others = room.online();
        let position = others.iter().position(|other| *other == pc);
        self.window.set_has_previous(position.is_some_and(|position| position > 0));
        self.window.set_has_next(position.is_some_and(|position| position + 1 < others.len()));

        let monitors = status.map(|status| status.monitors.as_slice()).unwrap_or_default();
        let mut names: Vec<String> = Vec::new();
        if monitors.len() > 1 {
            names.extend((1..=monitors.len()).map(|number| format!("Monitor {number}")));
            names.push("All monitors".to_owned());
        }
        if *self.monitors.borrow() != names {
            self.window.set_monitors(list(names.iter().map(SharedString::from).collect()));
            let main = monitors.iter().position(|monitor| monitor.primary).unwrap_or(0);
            self.window.set_monitor(main as i32);
            *self.monitors.borrow_mut() = names;
        }
    }

    /// Once a second: how fast pictures arrive.
    pub fn tick(&self) {
        let pictures = self.pictures.replace(0);
        let (width, height) = self.size.get();
        self.window.set_rate(match pictures {
            _ if !self.has_picture.get() => SharedString::new(),
            0 => format!("Nothing is changing · {width} × {height}").into(),
            1 => format!("1 picture a second · {width} × {height}").into(),
            many => format!("{many} pictures a second · {width} × {height}").into(),
        });
    }
}
