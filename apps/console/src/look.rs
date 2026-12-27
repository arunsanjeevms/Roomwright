//! The window that shows one student's screen, large, and where the teacher can
//! help with their own mouse and keyboard.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use rw_console::{LinkState, RequestError};
use rw_proto::{
    Codec, Command, HelpCommand, InputEvent, LookCommand, MonitorChoice, PointerButton, PublicKey,
    Reply, ScreenState, ViewOptions,
};
use slint::{
    CloseRequestResponse, ComponentHandle, Global, Image, SharedString, Timer, TimerMode,
    language::{PointerEventButton, PointerEventKind},
};

use crate::{
    app::{App, TOAST_TIME, list, scheme},
    keys,
    pictures::{CLOSE_UP, Shown},
    ui::{DeskState, LookWindow, Theme},
};

/// How large the window opens, in logical pixels.
const USUAL_SIZE: (f32, f32) = (1120.0, 760.0);
/// How long a program on the student's PC gets to copy something after Ctrl+C.
const COPY_PAUSE: Duration = Duration::from_millis(250);

/// Whether this window has the student's mouse and keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Control {
    #[default]
    None,
    /// The PC hasn't answered yet.
    Asked,
    Held,
}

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

    control: Cell<Control>,
    /// Counts requests for control, so that an answer that comes too late isn't
    /// taken for a new one.
    asked: Cell<u32>,
    /// Where the pointer was sent last.
    pointer: Cell<Option<(u16, u16)>>,
    /// The text both clipboards had in common last. Only something newer is sent.
    in_common: RefCell<Option<String>>,
    copy_timer: Timer,
    toast_timer: Timer,
}

impl Look {
    pub fn open(app: &Rc<App>, pc: PublicKey) -> Result<Self, slint::PlatformError> {
        let window = LookWindow::new()?;
        Theme::get(&window).invoke_choose(scheme(app.console.settings().view.colours));
        connect(&window, app);
        let look = Self {
            window,
            pc: Cell::new(pc),
            is_open: Cell::new(true),
            monitors: RefCell::default(),
            has_picture: Cell::new(false),
            pictures: Cell::new(0),
            size: Cell::new((0, 0)),
            control: Cell::default(),
            asked: Cell::default(),
            pointer: Cell::default(),
            in_common: RefCell::default(),
            copy_timer: Timer::default(),
            toast_timer: Timer::default(),
        };
        look.show_sequences(app);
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
        self.window.set_toast(SharedString::new());
        self.describe(app);
        self.ask(app);
    }

    fn stop(&self, app: &App) {
        self.give_back(app);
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
            for_class: false,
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
        // The PC took its mouse back when the connection ended.
        self.forget_control();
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
        let hold = app.console.hold(&pc);
        self.window.set_locked(hold.lock_input);
        self.window.set_eyes_up(hold.eyes_up.is_some());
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

    pub fn show_sequences(&self, app: &App) {
        let sequences = app.console.settings().lesson.sequences;
        let names = sequences.iter().map(|sequence| sequence.name.as_str().into()).collect();
        self.window.set_sequences(list(names));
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

    fn toast(&self, text: &str) {
        self.window.set_toast(text.into());
        let window = self.window.as_weak();
        self.toast_timer.start(TimerMode::SingleShot, TOAST_TIME, move || {
            if let Some(window) = window.upgrade() {
                window.set_toast(SharedString::new());
            }
        });
    }

    // ---- Helping with mouse and keyboard

    /// Asks this student's PC for something. Its answer no longer matters once
    /// another student is on show.
    fn request(
        &self,
        app: &App,
        command: HelpCommand,
        then: impl FnOnce(&Look, &App, Result<Reply, RequestError>) + Send + 'static,
    ) {
        let pc = self.pc.get();
        let answer = app.console.request(&pc, Command::Help(command));
        app.run(answer, move |app, result| {
            app.with_look(|look| {
                if look.pc.get() == pc {
                    then(look, app, result);
                }
            });
        });
    }

    /// Asks for the mouse and keyboard, on the monitor that is on show.
    pub fn take(&self, app: &App) {
        if self.control.get() == Control::None {
            self.control.set(Control::Asked);
        }
        let number = self.next_number();
        let command = HelpCommand::TakeControl(self.monitor());
        self.request(app, command, move |look, _, result| {
            if look.asked.get() != number {
                return;
            }
            match result {
                Ok(_) => {
                    look.control.set(Control::Held);
                    look.window.set_helping(true);
                    look.window.invoke_focus_screen();
                }
                Err(error) => {
                    look.forget_control();
                    look.toast(&format!("You can't help here right now: {error}"));
                }
            }
        });
    }

    fn next_number(&self) -> u32 {
        let number = self.asked.get().wrapping_add(1);
        self.asked.set(number);
        number
    }

    /// Gives mouse and keyboard back, also if they were only asked for.
    fn give_back(&self, app: &App) {
        if self.control.get() != Control::None {
            app.console.send(&self.pc.get(), &Command::Help(HelpCommand::EndControl));
        }
        self.forget_control();
    }

    fn forget_control(&self) {
        self.next_number();
        self.control.set(Control::None);
        self.pointer.set(None);
        *self.in_common.borrow_mut() = None;
        self.copy_timer.stop();
        self.window.set_helping(false);
    }

    fn input(&self, app: &App, event: InputEvent) {
        if self.control.get() == Control::Held {
            app.console.send_input(&self.pc.get(), event);
        }
    }

    /// The pointer moved or a button was used, at a place from 0 to 1.
    fn pointer(
        &self,
        app: &App,
        kind: PointerEventKind,
        button: PointerEventButton,
        (x, y): (f32, f32),
    ) {
        let part = |place: f32| (place.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16;
        let (x, y) = (part(x), part(y));
        let was_here = self.pointer.replace(Some((x, y))) == Some((x, y));
        let event = match (kind, button_of(button)) {
            (PointerEventKind::Move, _) if was_here => return,
            (PointerEventKind::Move, _) => InputEvent::Move { x, y },
            (PointerEventKind::Down, Some(button)) => {
                InputEvent::Button { button, down: true, x, y }
            }
            (PointerEventKind::Up, Some(button)) => {
                InputEvent::Button { button, down: false, x, y }
            }
            (PointerEventKind::Cancel, _) => InputEvent::ReleaseAll,
            _ => return,
        };
        self.input(app, event);
    }

    /// A notch is 60 logical pixels here and 120 units in Windows, which counts
    /// sideways the other way round.
    fn wheel(&self, app: &App, right: f32, up: f32) {
        let units = |amount: f32| (amount * 2.0).round() as i16;
        let (dx, dy) = (units(-right), units(up));
        if (dx, dy) != (0, 0) {
            self.input(app, InputEvent::Wheel { dx, dy });
        }
    }

    fn key(&self, app: &App, text: &str, down: bool, held: Held) {
        // AltGr arrives as Ctrl and Alt together. What it types is a letter,
        // unless it is one that needs no AltGr.
        let is_plain = text.chars().all(|letter| letter.is_ascii_alphanumeric());
        let shortcut =
            held.windows || held.control != held.alt || (held.control && held.alt && is_plain);
        let shares = self.window.get_share_clipboard() && down && held.control && !held.alt;
        if shares && text.eq_ignore_ascii_case("v") {
            self.send_what_is_new(app);
        }
        for event in keys::typed(text, down, shortcut) {
            self.input(app, event);
        }
        if shares && ["c", "x"].iter().any(|key| text.eq_ignore_ascii_case(key)) {
            let mailbox = app.mailbox.clone();
            self.copy_timer.start(TimerMode::SingleShot, COPY_PAUSE, move || {
                mailbox.post(|app| app.with_look(|look| look.fetch_copied_text(app, false)));
            });
        }
    }

    /// Presses keys that are written down as text.
    fn press(&self, app: &App, keys: &str) {
        match keys::parse(keys) {
            Ok(steps) => {
                self.request(app, HelpCommand::PressKeys(steps), |look, _, result| {
                    if let Err(error) = result {
                        look.toast(&format!("The keys weren't pressed: {error}"));
                    }
                });
                self.window.invoke_focus_screen();
            }
            Err(problem) => self.toast(&problem),
        }
    }

    // ---- Copied text

    fn send_copied_text(&self, app: &App) {
        let text = match (app.around.paste)() {
            Ok(text) if text.is_empty() => return self.toast("You haven't copied any text"),
            Ok(text) => text,
            Err(problem) => return self.toast(&format!("It can't be read: {problem}")),
        };
        *self.in_common.borrow_mut() = Some(text.clone());
        self.request(app, HelpCommand::SetClipboard(text), |look, app, result| {
            let name = app.room.borrow().label(&look.pc.get());
            look.toast(&match result {
                Ok(_) => format!("{name} can paste your text now"),
                Err(error) => format!("Your text wasn't sent: {error}"),
            });
        });
    }

    /// Right before Ctrl+V gets there, so that it pastes what the teacher copied.
    fn send_what_is_new(&self, app: &App) {
        let Ok(text) = (app.around.paste)() else { return };
        if text.is_empty() || self.in_common.borrow().as_ref() == Some(&text) {
            return;
        }
        let command = Command::Help(HelpCommand::SetClipboard(text.clone()));
        app.console.send(&self.pc.get(), &command);
        *self.in_common.borrow_mut() = Some(text);
    }

    /// `asked` if the teacher wants to hear how it went, and not only if it failed.
    fn fetch_copied_text(&self, app: &App, asked: bool) {
        self.request(app, HelpCommand::GetClipboard, move |look, app, result| {
            let copied = match result {
                Ok(Reply::Clipboard(text)) => text,
                Ok(_) => String::new(),
                Err(error) => return look.toast(&format!("The text didn't come: {error}")),
            };
            if copied.is_empty() {
                // It may be a picture. Older text of the teacher's mustn't take
                // its place at the next Ctrl+V.
                *look.in_common.borrow_mut() = (app.around.paste)().ok();
                if asked {
                    look.toast("There is no copied text on that PC");
                }
                return;
            }
            match (app.around.copy)(&copied) {
                Ok(()) if asked => look.toast("Copied. You can paste it on your PC now"),
                Ok(()) => {}
                Err(problem) => look.toast(&format!("Nothing was copied: {problem}")),
            }
            *look.in_common.borrow_mut() = Some(copied);
        });
    }
}

/// Which keys are down together with another one.
#[derive(Clone, Copy)]
struct Held {
    control: bool,
    alt: bool,
    windows: bool,
}

fn button_of(button: PointerEventButton) -> Option<PointerButton> {
    match button {
        PointerEventButton::Left => Some(PointerButton::Left),
        PointerEventButton::Right => Some(PointerButton::Right),
        PointerEventButton::Middle => Some(PointerButton::Middle),
        PointerEventButton::Back => Some(PointerButton::Back),
        PointerEventButton::Forward => Some(PointerButton::Forward),
        _ => None,
    }
}

fn connect(window: &LookWindow, app: &Rc<App>) {
    /// `on!(on_name(arguments) => |look, app| what to do)`
    macro_rules! on {
        ($name:ident($($argument:ident),*) => |$look:ident, $app:ident| $body:expr) => {
            window.$name({
                let app = Rc::downgrade(app);
                move |$($argument),*| {
                    if let Some($app) = app.upgrade() {
                        $app.with_look(|$look| $body);
                    }
                }
            });
        };
    }
    on!(on_previous() => |_look, app| app.look_at_neighbour(false));
    on!(on_next() => |_look, app| app.look_at_neighbour(true));
    on!(on_options_changed() => |look, app| {
        look.ask(&app);
        if look.control.get() != Control::None {
            look.take(&app);
        }
    });
    on!(on_save_picture() => |look, app| app.save_pictures(vec![look.pc()], look.monitor()));
    on!(on_toggle_eyes_up() => |look, app| app.toggle_eyes_up(&[look.pc()]));
    on!(on_toggle_lock() => |look, app| app.toggle_lock(&[look.pc()]));
    on!(on_toggle_help() => |look, app| match look.control.get() {
        Control::None => look.take(&app),
        Control::Asked | Control::Held => look.give_back(&app),
    });
    on!(on_pointer(kind, button, x, y) => |look, app| look.pointer(&app, kind, button, (x, y)));
    on!(on_wheel(dx, dy) => |look, app| look.wheel(&app, dx, dy));
    on!(on_key(text, down, control, alt, windows) => |look, app| {
        look.key(&app, &text, down, Held { control, alt, windows });
    });
    on!(on_let_go() => |look, app| look.input(&app, InputEvent::ReleaseAll));
    on!(on_press_keys(keys) => |look, app| look.press(&app, &keys));
    on!(on_press_sequence(index) => |look, app| {
        let sequences = app.console.settings().lesson.sequences;
        if let Some(sequence) = usize::try_from(index).ok().and_then(|index| sequences.get(index)) {
            look.press(&app, &sequence.keys);
        }
    });
    on!(on_send_clipboard() => |look, app| look.send_copied_text(&app));
    on!(on_fetch_clipboard() => |look, app| look.fetch_copied_text(&app, true));
    window.window().on_close_requested({
        let app = Rc::downgrade(app);
        move || {
            if let Some(app) = app.upgrade() {
                app.with_look(|look| look.close(&app));
            }
            CloseRequestResponse::HideWindow
        }
    });
}
