//! A console that nobody sees, used the way a teacher uses it.

use std::{
    cell::RefCell,
    error::Error,
    net::SocketAddr,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use i_slint_backend_testing::ElementHandle;
use jiff::tz::TimeZone;
use roomwright_console::{
    app::{App, Mailbox, Surroundings},
    pictures::Pictures,
    practice::PracticeClass,
    ui::{DeskState, DeskView, LookWindow, MainWindow, SheetKind, Theme},
};
use rw_console::{Console, ConsoleConfig};
use rw_link::Identity;
use rw_ui::offscreen::{Actor, Stage};
use slint::{
    ComponentHandle, Global, Model,
    language::ColorScheme,
    platform::{Key, WindowEvent},
};
use tempfile::TempDir;
use tokio::runtime::Runtime;

use crate::slide::MadeUpScreen;

const PATIENCE: Duration = Duration::from_secs(40);
const SIZE: (f32, f32) = (1280.0, 800.0);
const LOOK_SIZE: (f32, f32) = (1120.0, 760.0);
/// Pictures are this much larger than on an ordinary screen, so that they stay
/// sharp on others.
const SCALE: f32 = 1.5;

type Done = Result<(), Box<dyn Error>>;

pub struct Show {
    out: PathBuf,
    began: Instant,
    stage: Stage,
    app: Rc<App>,
    console: Console,
    class: Option<PracticeClass>,
    runtime: Runtime,
    _folder: TempDir,
}

impl Show {
    pub fn open(out: &Path, with_class: bool) -> Result<Self, Box<dyn Error>> {
        let folder = TempDir::new()?;
        let runtime =
            tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let stage = Stage::set_up()?;
        let mailbox = Mailbox::new(|| ());
        let pictures = Pictures::start(mailbox.signals())?;
        let config = ConsoleConfig { folder: folder.path().into(), listen: None };
        let starting = Console::start(config, Identity::generate()?, pictures.handler());
        let (console, events) = runtime.block_on(starting)?;
        let handle = console.handle();
        handle.change_settings(|settings| {
            settings.display_name = "Ms Okonkwo".into();
            settings.school = "Hill Road School".into();
        })?;
        let class = match with_class {
            true => Some(runtime.block_on(PracticeClass::start(&handle))?),
            false => None,
        };
        let clipboard = Rc::<RefCell<String>>::default();
        let copied = Rc::clone(&clipboard);
        let around = Surroundings {
            place_window: Box::new(|_, _, _| ()),
            ask_where: Box::new(|_, done| done(None)),
            search_targets: Box::new(Vec::<SocketAddr>::new),
            own_addresses: Box::new(|| vec!["ROOM-4".into(), "10.0.4.2".into()]),
            picture_folder: folder.path().join("Pictures"),
            copy: Box::new(move |text| {
                text.clone_into(&mut copied.borrow_mut());
                Ok(())
            }),
            paste: Box::new(move || Ok(clipboard.borrow().clone())),
            open_practice: None,
            screen: Box::new(MadeUpScreen::new(&stage)?),
            plays_video: Box::new(|| true),
            zone: TimeZone::system(),
        };
        let app = App::start(handle, events, pictures, mailbox, around, runtime.handle().clone())?;
        stage.show(app.window(), SIZE.0, SIZE.1, SCALE)?;
        let show = Self {
            out: out.to_owned(),
            began: Instant::now(),
            stage,
            app,
            console,
            class,
            runtime,
            _folder: folder,
        };
        show.colours(ColorScheme::Light);
        if with_class {
            show.until("everyone's screen is on the board", || {
                show.desks().iter().all(|desk| desk.state == DeskState::Live)
            });
        }
        Ok(show)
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
        self.stage.catch_up(self.began.elapsed());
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
            assert!(Instant::now() < end, "gave up waiting until {what}");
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

    pub fn click(&self, name: &str) {
        click_in(self, self.app.window(), name);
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
            "About Roomwright" => SheetKind::About,
            "Eyes up in other words…" => SheetKind::EyesUp,
            other => panic!("there is no menu entry {other:?}"),
        });
        self.wait(Duration::from_millis(50));
    }

    /// Closes a dialog, and then lets go of whoever is chosen.
    pub fn escape(&self) {
        self.main().key(Key::Escape);
        self.wait(Duration::from_millis(30));
    }

    pub fn colours(&self, scheme: ColorScheme) {
        Theme::get(self.app.window()).invoke_choose(scheme);
    }

    /// Opens a student's screen in the close-up window for a while.
    pub fn look_at(&self, name: &str, action: impl FnOnce(&Look) -> Done) -> Done {
        if !self.sees("Look at this screen") {
            self.click(name);
        }
        self.click("Look at this screen");
        let window = self.app.look_window().ok_or("no close-up window")?;
        self.stage.show(&window, LOOK_SIZE.0, LOOK_SIZE.1, SCALE)?;
        self.until("the picture arrives", || window.get_state() == DeskState::Live);
        self.wait(Duration::from_millis(1_500));
        let look = Look { show: self, window };
        let done = action(&look);
        look.window.window().dispatch_event(WindowEvent::CloseRequested);
        self.wait(Duration::from_millis(100));
        done
    }

    pub fn save(&self, name: &str) -> Done {
        // Whatever moves begins to do so when it is drawn for the first time.
        self.main().picture()?;
        self.wait(Duration::from_millis(250));
        self.main().save(&self.out.join(format!("{name}.png")))
    }

    /// Photographs the strip on the shared monitor.
    pub fn save_strip(&self, name: &str) -> Done {
        let strip = self.app.strip().ok_or("no strip")?;
        // It is as wide as what it says.
        self.stage.show(&strip, 200.0, 46.0, SCALE)?;
        let width = strip.get_needed_width();
        let strip = self.stage.show(&strip, width, 46.0, SCALE)?;
        strip.save(&self.out.join(format!("{name}.png")))
    }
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
        self.actor().picture()?;
        self.show.wait(Duration::from_millis(250));
        self.actor().save(&self.show.out.join(format!("{name}.png")))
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
    // Somewhere without a tooltip or anything that lights up.
    actor.move_to(520.0, 2.0);
    show.wait(Duration::from_millis(30));
}
