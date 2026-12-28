//! Typing commands on a student's PC, in a window of its own for each PC.
//!
//! The command line itself runs over there. This window passes on keys and draws what
//! comes back. It says so when the command line has ended, and offers a new one.

mod colours;
mod keys;
mod screen;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use rw_console::{LinkState, RequestError, WindowPlace};
use rw_proto::{
    Command, LONGEST_INPUT, PublicKey, Role, Shell, TerminalCommand, TerminalEvent, TerminalId,
    TerminalSize,
};
use rw_terminal::{Held, Key, Run, Size};
use slint::{
    CloseRequestResponse, Color, ComponentHandle, Global, ModelRc, PlatformError, SharedString,
    Timer, TimerMode, VecModel,
};

use crate::{
    app::{App, TOAST_TIME, list, on, scheme},
    ui::{TerminalRow, TerminalRun, TerminalWindow, Theme},
};
use colours::Rgb;
use keys::Pressed;
use screen::{Line, Screen};

/// How large a window opens, in logical pixels.
const USUAL_SIZE: (f32, f32) = (940.0, 620.0);
/// So much further down and to the right than the one before it, so that both are seen.
const APART: f32 = 32.0;
/// Before the window knows how much room there is.
const SOME_SIZE: Size = Size { columns: 80, rows: 24 };
/// The first letter after a quiet moment is drawn at once. While a program writes
/// without a pause, it is drawn as often as anyone can see.
const DRAWING_PAUSE: Duration = Duration::from_millis(33);
/// A window that is being made larger settles for this long before the PC hears of it.
const SIZE_PAUSE: Duration = Duration::from_millis(100);
/// Anything longer belongs into a file, in bytes.
const LONGEST_PASTE: usize = 256 * 1024;
/// In the order in which the window offers them.
const SHELLS: [Shell; 2] = [Shell::CommandPrompt, Shell::PowerShell];

/// How far the command line in a window has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// It is asked for as soon as the window knows how much room there is.
    Planned,
    /// The PC hasn't answered yet. It keeps what is typed until then.
    Asked,
    Open,
    Over,
}

/// The windows with command lines. Closed ones are kept for the next time.
#[derive(Default)]
pub(crate) struct CommandLines {
    windows: RefCell<Vec<Rc<CommandLine>>>,
    last_id: Cell<u32>,
}

impl CommandLines {
    fn open(&self) -> Vec<Rc<CommandLine>> {
        self.windows.borrow().iter().filter(|line| line.is_open.get()).cloned().collect()
    }

    fn next_id(&self) -> TerminalId {
        self.last_id.set(self.last_id.get().wrapping_add(1));
        TerminalId(self.last_id.get())
    }

    /// Every window there is, also those that wait to be used again.
    pub fn windows(&self) -> Vec<TerminalWindow> {
        self.windows.borrow().iter().map(|line| line.window.clone_strong()).collect()
    }
}

impl App {
    pub(crate) fn connect_command_lines(self: &Rc<Self>) {
        on!(self, on_command_line() => |app| app.command_line_for_chosen());
    }

    /// The one PC that is chosen, if this console may type commands there.
    pub(crate) fn may_command(&self) -> Option<PublicKey> {
        let room = self.room.borrow();
        let (chosen, online) = (room.chosen(), room.chosen_online());
        match (chosen.as_slice(), online.as_slice()) {
            ([_], [pc]) => Some(*pc).filter(|pc| self.console.role(pc) == Some(Role::Admin)),
            _ => None,
        }
    }

    fn command_line_for_chosen(self: &Rc<Self>) {
        let Some(pc) = self.may_command() else { return };
        let open = self.command_lines.open();
        if let Some(line) = open.iter().find(|line| line.pc.get() == pc) {
            (self.around.raise)(line.window.window());
            line.window.invoke_focus_screen();
            return;
        }
        if let Err(error) = self.open_command_line(pc, open.last()) {
            self.tell("The window could not be opened", &format!("The reason: {error}."));
        }
    }

    fn open_command_line(
        self: &Rc<Self>,
        pc: PublicKey,
        before: Option<&Rc<CommandLine>>,
    ) -> Result<(), PlatformError> {
        let waiting = {
            let windows = self.command_lines.windows.borrow();
            windows.iter().find(|line| !line.is_open.get()).cloned()
        };
        let line = match waiting {
            Some(line) => line,
            None => {
                let line = CommandLine::new(self)?;
                let place = before.map(|before| next_to(before.window.window()));
                (self.around.place_window)(line.window.window(), USUAL_SIZE, place);
                self.command_lines.windows.borrow_mut().push(Rc::clone(&line));
                line
            }
        };
        line.begin_for(self, pc);
        line.window.show()?;
        line.window.invoke_focus_screen();
        self.keep_share_in_place();
        Ok(())
    }

    /// The windows with command lines that are open, the oldest first.
    pub fn command_line_windows(&self) -> Vec<TerminalWindow> {
        self.command_lines.open().iter().map(|line| line.window.clone_strong()).collect()
    }

    fn command_line(&self, pc: PublicKey, id: TerminalId) -> Option<Rc<CommandLine>> {
        let mut open = self.command_lines.open().into_iter();
        open.find(|line| (line.pc.get(), line.id.get()) == (pc, id))
    }

    pub(crate) fn command_line_event(self: &Rc<Self>, pc: PublicKey, event: &TerminalEvent) {
        let (TerminalEvent::Output { id, .. } | TerminalEvent::Ended(id)) = event;
        let Some(line) = self.command_line(pc, *id) else { return };
        match event {
            TerminalEvent::Output { piece, .. } => line.take_in(self, piece),
            TerminalEvent::Ended(_) => line.end("This command line has ended."),
        }
    }

    pub(crate) fn command_link_changed(&self, pc: PublicKey, state: LinkState) {
        for line in self.command_lines.open() {
            if line.pc.get() == pc {
                line.link_changed(self, state);
            }
        }
    }

    pub(crate) fn describe_command_lines(&self) {
        self.command_lines.open().iter().for_each(|line| line.describe(self));
    }

    /// This PC is no longer in the room.
    pub(crate) fn forget_command_line(&self, pc: PublicKey) {
        for line in self.command_lines.open() {
            if line.pc.get() == pc {
                line.close(self);
                let _ = line.window.hide();
            }
        }
    }
}

struct CommandLine {
    window: TerminalWindow,
    pc: Cell<PublicKey>,
    is_open: Cell<bool>,
    id: Cell<TerminalId>,
    state: Cell<State>,
    screen: RefCell<Screen>,
    /// What the PC is called, whoever works there.
    name: RefCell<String>,

    rows: Rc<VecModel<TerminalRow>>,
    /// What was drawn last. Only lines that differ from it are drawn again.
    drawn: RefCell<Vec<Line>>,
    is_stale: Cell<bool>,
    /// Pieces of output that the PC doesn't know yet to have arrived.
    pieces: Cell<u32>,
    /// Text of several lines, until the teacher has decided about it.
    held_back: RefCell<String>,

    draw_timer: Timer,
    size_timer: Timer,
    toast_timer: Timer,
}

impl CommandLine {
    fn new(app: &Rc<App>) -> Result<Rc<Self>, PlatformError> {
        let window = TerminalWindow::new()?;
        Theme::get(&window).invoke_choose(scheme(app.console.settings().view.colours));
        window.set_ground(colour(colours::GROUND));
        window.set_ink(colour(colours::INK));
        let rows = Rc::<VecModel<TerminalRow>>::default();
        window.set_rows(ModelRc::from(Rc::clone(&rows)));
        let line = Rc::new(Self {
            window,
            pc: Cell::new(PublicKey([0; 32])),
            is_open: Cell::new(false),
            id: Cell::new(TerminalId(0)),
            state: Cell::new(State::Over),
            screen: RefCell::new(Screen::new(SOME_SIZE)),
            name: RefCell::default(),
            rows,
            drawn: RefCell::default(),
            is_stale: Cell::default(),
            pieces: Cell::default(),
            held_back: RefCell::default(),
            draw_timer: Timer::default(),
            size_timer: Timer::default(),
            toast_timer: Timer::default(),
        });
        connect(&line, app);
        Ok(line)
    }

    // ---- From the first to the last

    fn begin_for(self: &Rc<Self>, app: &Rc<App>, pc: PublicKey) {
        self.pc.set(pc);
        self.is_open.set(true);
        let shell = app.console.settings().run.shell;
        let index = SHELLS.iter().position(|other| *other == shell);
        self.window.set_shell(index.unwrap_or(0) as i32);
        self.window.set_toast(SharedString::new());
        self.describe(app);
        self.begin(app);
    }

    /// Begins a new command line, in place of the one that is there.
    fn begin(self: &Rc<Self>, app: &Rc<App>) {
        self.end_theirs(app);
        self.id.set(app.command_lines.next_id());
        self.state.set(State::Planned);
        *self.screen.borrow_mut() = Screen::new(SOME_SIZE);
        self.pieces.set(0);
        self.paste_not();
        self.window.set_over(SharedString::new());
        self.window.set_opening(true);
        self.draw();
        self.fit(app);
    }

    fn shell(&self) -> Shell {
        let index = usize::try_from(self.window.get_shell()).unwrap_or(0);
        SHELLS.get(index).copied().unwrap_or_default()
    }

    /// Asks for the command line, or says how much room there is now.
    fn fit(&self, app: &Rc<App>) {
        let part = |count: i32| u16::try_from(count).ok().filter(|count| *count > 0);
        let window = &self.window;
        let (Some(columns), Some(rows)) = (part(window.get_columns()), part(window.get_lines()))
        else {
            // The window isn't there yet. It will say so once it is.
            return;
        };
        let state = self.state.get();
        let size = TerminalSize::new(columns, rows);
        let terminal_size = Size { columns: size.columns, rows: size.rows };
        if state == State::Over
            || (state != State::Planned && self.screen.borrow().terminal.size() == terminal_size)
        {
            return;
        }
        self.screen.borrow_mut().terminal.resize(terminal_size);
        self.draw();
        if state == State::Planned {
            self.ask(app, size);
        } else {
            self.send(app, TerminalCommand::Resize { id: self.id.get(), size });
        }
    }

    fn ask(&self, app: &Rc<App>, size: TerminalSize) {
        self.state.set(State::Asked);
        let (pc, id) = (self.pc.get(), self.id.get());
        let open = TerminalCommand::Open { id, shell: self.shell(), size };
        let answer = app.console.request(&pc, Command::Terminal(open));
        app.run(answer, move |app, result| {
            // The teacher may have closed the window or begun another one.
            let Some(line) = app.command_line(pc, id) else { return };
            match result {
                Ok(_) if line.state.get() == State::Asked => {
                    line.state.set(State::Open);
                    line.window.set_opening(false);
                }
                Ok(_) => {}
                Err(error) => {
                    if error == RequestError::TimedOut {
                        // Or it would stay open there without anyone to use it.
                        line.send(app, TerminalCommand::Close(id));
                    }
                    line.end(&format!("It can't be opened: {error}."));
                }
            }
        });
    }

    fn send(&self, app: &App, command: TerminalCommand) {
        app.console.send(&self.pc.get(), &Command::Terminal(command));
    }

    /// Ends the command line on the other PC, if there is one.
    fn end_theirs(&self, app: &App) {
        if matches!(self.state.get(), State::Asked | State::Open) {
            self.send(app, TerminalCommand::Close(self.id.get()));
        }
        self.state.set(State::Over);
    }

    /// What it wrote stays readable.
    fn end(&self, why: &str) {
        self.state.set(State::Over);
        self.paste_not();
        self.window.set_opening(false);
        self.window.set_over(why.into());
    }

    fn link_changed(&self, app: &App, state: LinkState) {
        if !matches!(self.state.get(), State::Asked | State::Open) {
            return;
        }
        if state == LinkState::Online {
            // This is a new connection, and the command line belonged to the old one.
            self.send(app, TerminalCommand::Close(self.id.get()));
        }
        self.end("The connection to this PC was lost, and the command line ended with it.");
    }

    fn close(&self, app: &App) {
        self.end_theirs(app);
        self.is_open.set(false);
        self.draw_timer.stop();
        self.size_timer.stop();
        // Everything it wrote can be quite a lot.
        *self.screen.borrow_mut() = Screen::new(SOME_SIZE);
        self.paste_not();
        self.draw();
    }

    // ---- What is on show

    fn describe(&self, app: &App) {
        let pc = self.pc.get();
        let room = app.room.borrow();
        self.window.set_student(room.label(&pc).into());
        let user = room.status(&pc).and_then(|status| status.user.as_deref());
        self.window.set_user(user.unwrap_or_default().into());
        let settings = app.console.settings();
        *self.name.borrow_mut() = settings.pc(&pc).map(|pc| pc.name.clone()).unwrap_or_default();
        self.show_note();
    }

    fn show_note(&self) {
        let (screen, name) = (self.screen.borrow(), self.name.borrow());
        self.window.set_note(match running(screen.terminal.title()) {
            Some(program) => format!("{name} · running {program}").into(),
            None => name.as_str().into(),
        });
    }

    fn take_in(self: &Rc<Self>, app: &Rc<App>, piece: &[u8]) {
        let answer = self.screen.borrow_mut().terminal.take_in(piece);
        self.type_in(app, answer);
        self.pieces.set(self.pieces.get() + 1);
        self.draw_soon(app);
    }

    fn draw_soon(self: &Rc<Self>, app: &Rc<App>) {
        self.is_stale.set(true);
        if !self.draw_timer.running() {
            self.draw_what_is_new(app);
        }
    }

    fn draw_what_is_new(self: &Rc<Self>, app: &Rc<App>) {
        if !self.is_stale.replace(false) {
            return;
        }
        self.draw();
        // Only now may more of it come.
        let pieces = self.pieces.take();
        if pieces > 0 && self.state.get() != State::Over {
            self.send(app, TerminalCommand::Seen { id: self.id.get(), pieces });
        }
        let (line, app) = (Rc::downgrade(self), Rc::downgrade(app));
        self.draw_timer.start(TimerMode::SingleShot, DRAWING_PAUSE, move || {
            if let (Some(line), Some(app)) = (line.upgrade(), app.upgrade()) {
                line.draw_what_is_new(&app);
            }
        });
    }

    fn draw(&self) {
        let screen = self.screen.borrow();
        let lines = screen.lines();
        let mut drawn = self.drawn.borrow_mut();
        if lines.len() == drawn.len() {
            let pairs = lines.iter().zip(drawn.iter()).enumerate();
            for (index, (line, _)) in pairs.filter(|(_, (line, before))| line != before) {
                slint::Model::set_row_data(&*self.rows, index, row(line));
            }
        } else {
            self.rows.set_vec(lines.iter().map(row).collect::<Vec<_>>());
        }
        *drawn = lines;

        let window = &self.window;
        let (size, place) = screen.bar();
        window.set_bar_size(size);
        window.set_bar_place(place);
        let (row, column) = screen.cursor().map_or((-1, 0), |(row, at)| (row.into(), at.into()));
        window.set_cursor_row(row);
        window.set_cursor_column(column);
        window.set_has_marked(screen.has_mark());
        window.set_spoken(screen.text().into());
        drop(screen);
        self.show_note();
    }

    /// Changes what is in view or marked, and shows it.
    fn change(self: &Rc<Self>, app: &Rc<App>, change: impl FnOnce(&mut Screen)) {
        change(&mut self.screen.borrow_mut());
        self.draw_soon(app);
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

    // ---- What the teacher does

    /// Sends what has been typed, in the way that terminals write it down.
    fn type_in(&self, app: &App, keys: String) {
        if !keys.is_empty() && matches!(self.state.get(), State::Asked | State::Open) {
            self.send(app, TerminalCommand::Type { id: self.id.get(), keys });
        }
    }

    fn key(self: &Rc<Self>, app: &Rc<App>, text: &str, held: Held) {
        let has_mark = self.screen.borrow().has_mark();
        match keys::pressed(text, held, has_mark) {
            Pressed::Send(Key::Enter) if self.state.get() == State::Over => self.begin(app),
            Pressed::Send(key) => {
                let keys = self.screen.borrow().terminal.key(key, held);
                self.type_in(app, keys);
                self.go_to_end(app);
            }
            Pressed::Copy => self.copy(app),
            Pressed::Paste => self.paste(app),
            Pressed::MarkAll => self.change(app, Screen::mark_all),
            Pressed::ForgetMark => self.change(app, Screen::forget_mark),
            Pressed::Lines(lines) => self.change(app, |screen| screen.move_lines(lines)),
            Pressed::Pages(pages) => self.change(app, |screen| screen.move_pages(pages)),
            Pressed::Start => self.change(app, |screen| screen.scroll_to(0.0)),
            Pressed::End => self.go_to_end(app),
            Pressed::Nothing => {}
        }
    }

    /// Whoever types wants to see it. Nothing is drawn if the end is in view already,
    /// or the letter that comes back would have to wait for the next drawing.
    fn go_to_end(self: &Rc<Self>, app: &Rc<App>) {
        if !self.screen.borrow().is_at_end() {
            self.change(app, |screen| {
                screen.forget_mark();
                screen.go_to_end();
            });
        }
    }

    fn copy(self: &Rc<Self>, app: &Rc<App>) {
        let text = self.screen.borrow().marked_text();
        if text.is_empty() {
            return self.toast("Drag over some text first");
        }
        match (app.around.copy)(&text.replace('\n', "\r\n")) {
            Ok(()) => self.change(app, Screen::forget_mark),
            Err(problem) => self.toast(&format!("Nothing was copied: {problem}")),
        }
    }

    fn paste(self: &Rc<Self>, app: &Rc<App>) {
        if self.state.get() == State::Over {
            return;
        }
        let text = match (app.around.paste)() {
            Ok(text) => text,
            Err(problem) => return self.toast(&format!("It can't be read: {problem}")),
        };
        // With the end of its last line, that would run at once as well.
        let text = text.trim_end_matches(['\r', '\n']);
        if text.is_empty() {
            return self.toast("You haven't copied any text");
        }
        if text.len() > LONGEST_PASTE {
            return self.toast("That is too long to paste. Hand it out as a file instead");
        }
        let lines = text.lines().count();
        if lines > 1 && !self.screen.borrow().terminal.marks_pastes() {
            text.clone_into(&mut self.held_back.borrow_mut());
            return self.window.set_pasted_lines(lines as i32);
        }
        self.put_in(app, text);
    }

    fn put_in(self: &Rc<Self>, app: &Rc<App>, text: &str) {
        let keys = self.screen.borrow().terminal.paste(text);
        for part in parts(&keys, LONGEST_INPUT) {
            self.type_in(app, part.to_owned());
        }
        self.go_to_end(app);
    }

    fn paste_anyway(self: &Rc<Self>, app: &Rc<App>) {
        let text = self.held_back.take();
        self.paste_not();
        self.put_in(app, &text);
    }

    fn paste_not(&self) {
        self.held_back.borrow_mut().clear();
        self.window.set_pasted_lines(0);
    }
}

fn connect(line: &Rc<CommandLine>, app: &Rc<App>) {
    /// `on!(on_name(arguments) => |line, app| what to do)`
    macro_rules! on {
        ($name:ident($($argument:ident),*) => |$line:ident, $app:ident| $body:expr) => {
            line.window.$name({
                let (line, app) = (Rc::downgrade(line), Rc::downgrade(app));
                move |$($argument),*| {
                    if let (Some($line), Some($app)) = (line.upgrade(), app.upgrade()) {
                        $body;
                    }
                }
            });
        };
    }
    on!(on_key(text, control, alt, shift) => |line, app| {
        line.key(&app, &text, Held { control, alt, shift });
    });
    on!(on_again() => |line, app| line.begin(&app));
    on!(on_shell_chosen() => |line, app| {
        let shell = line.shell();
        app.change_settings(|settings| settings.run.shell = shell);
        line.begin(&app);
    });
    on!(on_resized() => |line, app| {
        let (waiting, app) = (Rc::downgrade(&line), Rc::downgrade(&app));
        line.size_timer.start(TimerMode::SingleShot, SIZE_PAUSE, move || {
            if let (Some(line), Some(app)) = (waiting.upgrade(), app.upgrade()) {
                line.fit(&app);
            }
        });
    });
    on!(on_mark(column, row, further) => |line, app| {
        line.change(&app, |screen| screen.begin_mark(column, row, further));
    });
    on!(on_mark_to(column, row) => |line, app| {
        line.change(&app, |screen| screen.mark_to(column, row));
    });
    on!(on_mark_word(column, row) => |line, app| {
        line.change(&app, |screen| screen.mark_word(column, row));
    });
    on!(on_mark_all() => |line, app| line.change(&app, Screen::mark_all));
    on!(on_scrolled(lines) => |line, app| line.change(&app, |screen| screen.scroll(lines)));
    on!(on_scrolled_to(place) => |line, app| {
        line.change(&app, |screen| screen.scroll_to(place));
    });
    on!(on_copy() => |line, app| line.copy(&app));
    on!(on_paste() => |line, app| line.paste(&app));
    on!(on_paste_anyway() => |line, app| line.paste_anyway(&app));
    on!(on_paste_not() => |line, _app| line.paste_not());
    line.window.window().on_close_requested({
        let (line, app) = (Rc::downgrade(line), Rc::downgrade(app));
        move || {
            if let (Some(line), Some(app)) = (line.upgrade(), app.upgrade()) {
                line.close(&app);
            }
            CloseRequestResponse::HideWindow
        }
    });
}

/// A little further down and to the right.
fn next_to(window: &slint::Window) -> WindowPlace {
    let apart = (APART * window.scale_factor()).round() as i32;
    let (corner, size) = (window.position(), window.size());
    WindowPlace {
        left: corner.x + apart,
        top: corner.y + apart,
        width: size.width,
        height: size.height,
        maximised: false,
    }
}

/// The program that a command line is busy with, from the title that it gives its
/// window: "C:\Windows\System32\cmd.exe - ping example.org".
fn running(title: &str) -> Option<&str> {
    let (_, program) = title.split_once(" - ")?;
    Some(program.trim()).filter(|program| !program.is_empty())
}

fn colour([red, green, blue]: Rgb) -> Color {
    Color::from_rgb_u8(red, green, blue)
}

fn row(line: &Line) -> TerminalRow {
    TerminalRow {
        runs: list(line.runs.iter().map(run).collect()),
        marked_from: line.marked.start.into(),
        marked_to: line.marked.end.into(),
    }
}

fn run(run: &Run) -> TerminalRun {
    let (ink, paper) = colours::of(&run.style, &run.text);
    TerminalRun {
        column: run.column.into(),
        columns: run.columns.into(),
        text: run.text.as_str().into(),
        ink: colour(ink),
        paper: paper.map(colour).unwrap_or_default(),
        bold: run.style.bold,
        italic: run.style.italic,
        underlined: run.style.underlined,
        struck: run.style.struck,
    }
}

/// Cuts a text into parts of at most this many bytes, between two letters.
fn parts(text: &str, most: usize) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let (part, after) = rest.split_at(rest.floor_char_boundary(most));
        rest = after;
        (!part.is_empty()).then_some(part)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_tells_what_is_running() {
        for (title, program) in [
            (r"C:\WINDOWS\system32\cmd.exe - ping  example.org", Some("ping  example.org")),
            (r"C:\WINDOWS\system32\cmd.exe", None),
            ("Windows PowerShell", None),
            ("cmd - ", None),
            ("", None),
        ] {
            assert_eq!(running(title), program, "{title}");
        }
    }

    #[test]
    fn long_text_is_cut_between_letters() {
        assert_eq!(parts("abcde", 2).collect::<Vec<_>>(), ["ab", "cd", "e"]);
        assert_eq!(parts("aäöü", 4).collect::<Vec<_>>(), ["aä", "öü"]);
        assert_eq!(parts("", 4).count(), 0);
        let long = "好".repeat(LONGEST_INPUT);
        assert!(parts(&long, LONGEST_INPUT).all(|part| part.len() <= LONGEST_INPUT));
        assert_eq!(parts(&long, LONGEST_INPUT).collect::<String>(), long);
    }
}
