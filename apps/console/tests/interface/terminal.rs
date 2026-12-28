//! Typing commands on a student's PC.

use i_slint_backend_testing::ElementHandle;
use jiff::Timestamp;
use roomwright_console::ui::TerminalWindow;
use rw_proto::{Role, Shell};
use rw_student::Deed;
use slint::{ComponentHandle, platform::Key};

use crate::teacher::{Teacher, centre};

const WIDTH: f32 = 940.0;
const HEIGHT: f32 = 620.0;

/// The window with a command line, and the teacher who works with it.
struct Line<'a> {
    teacher: &'a Teacher,
    window: TerminalWindow,
}

impl<'a> Line<'a> {
    /// Chooses a PC, opens its command line and waits until it is ready.
    fn open(teacher: &'a Teacher, pc: &str) -> Self {
        teacher.click(pc);
        teacher.click("Command line");
        let window = teacher.app.command_line_windows().pop().expect("no window came");
        teacher.stage.show(&window, WIDTH, HEIGHT, 1.0).unwrap();
        let line = Self { teacher, window };
        teacher.until("it is open", || !line.window.get_opening());
        line.waits_for(">");
        line
    }

    fn text(&self) -> String {
        self.window.get_spoken().into()
    }

    fn waits_for(&self, text: &str) {
        self.teacher.until(&format!("it says {text:?}"), || self.text().contains(text));
    }

    fn type_text(&self, text: &str) {
        self.teacher.stage.on(&self.window).type_text(text);
        self.teacher.breathe();
    }

    fn key(&self, key: Key) {
        self.teacher.stage.on(&self.window).key(key);
        self.teacher.breathe();
    }

    fn with(&self, held: Key, key: &str) {
        self.teacher.stage.on(&self.window).holding(held, |actor| actor.key(key));
        self.teacher.breathe();
    }

    fn run(&self, command: &str) {
        self.type_text(command);
        self.key(Key::Return);
    }

    fn click(&self, name: &str) {
        let (x, y) = centre(&self.window, name);
        self.teacher.stage.on(&self.window).click(x, y);
        self.teacher.breathe();
    }

    /// Where the edge between two letters is, half way down a line.
    fn place(&self, column: f32, line: f32) -> (f32, f32) {
        let screen = ElementHandle::find_by_accessible_label(&self.window, "Command line").next();
        let (at, size) = screen.map(|it| (it.absolute_position(), it.size())).unwrap();
        let cell = (size.width - 28.0) / (self.window.get_columns() as f32 + 0.5);
        let height = (size.height - 16.0) / (self.window.get_lines() as f32 + 0.5);
        (at.x + 12.0 + cell * column, at.y + 8.0 + height * (line + 0.5))
    }

    /// The line on the screen that says this, counted from the top.
    fn row_of(&self, text: &str) -> f32 {
        let text_there = self.text();
        let row = text_there.lines().position(|line| line == text);
        row.unwrap_or_else(|| panic!("no line says {text:?}: {text_there}")) as f32
    }
}

#[test]
fn commands_run_on_the_students_pc_and_the_student_knows() {
    let (teacher, students) = Teacher::with_class_as(Role::Admin, 1);
    let pc = &students[0].pc;
    let line = Line::open(&teacher, "LAB-01");
    line.waits_for(r"C:\Users\student1>");
    teacher.until("the student knows", || students[0].watching().command_line == ["Ms Okonkwo"]);
    assert!(pc.news().iter().any(|news| news.deed == Deed::OpenedCommandLine));
    assert_eq!(line.window.get_student(), "LAB-01");
    assert_eq!(line.window.get_user(), "student1");

    line.run("echo one two three");
    line.waits_for("\none two three\n");
    // The next letter goes behind the prompt, and the window says so.
    line.type_text("dir");
    line.waits_for(r"student1>dir");
    assert_eq!(line.window.get_cursor_column(), r"C:\Users\student1>dir".len() as i32);
    let last = line.text().lines().count() as i32 - 1;
    assert_eq!(line.window.get_cursor_row(), last);
    // Ctrl+C gets there, too, as long as nothing is marked.
    line.with(Key::Control, "c");
    line.waits_for("dir^C");

    line.run("exit");
    teacher.until("it has ended", || line.window.get_over() == "This command line has ended.");
    teacher.until("the student knows", || students[0].watching().command_line.is_empty());
    assert_eq!(pc.open_shells(), 0);
    assert!(line.text().contains("one two three"), "it can still be read");

    line.key(Key::Return);
    teacher.until("a new one is there", || pc.open_shells() == 1);
    line.waits_for(r"C:\Users\student1>");
    assert_eq!(line.window.get_over(), "");
    assert!(!line.text().contains("one two three"));

    line.window.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
    teacher.until("it is closed there as well", || pc.open_shells() == 0);
    assert!(teacher.app.command_line_windows().is_empty());

    // The log knows who opened it, but not what they typed.
    let log = teacher.handle().actions(Timestamp::MIN, Timestamp::MAX, 20).unwrap();
    let names: Vec<_> = log.iter().map(|entry| entry.record.action.as_str()).collect();
    assert_eq!(names.iter().filter(|name| **name == "terminal.open").count(), 2);
    assert!(!format!("{log:?}").contains("one two three"));
    teacher.close();
}

#[test]
fn only_administrators_are_offered_a_command_line() {
    let (teacher, _students) = Teacher::with_class(1);
    teacher.click("LAB-01");
    assert!(!teacher.sees("Command line"));
    assert!(!teacher.app.window().get_can_command());
    // The key doesn't do it either.
    teacher.app.window().invoke_command_line();
    assert!(teacher.app.command_line_windows().is_empty());
    teacher.close();
}

#[test]
fn every_pc_has_a_window_of_its_own() {
    let (teacher, students) = Teacher::with_class_as(Role::Admin, 2);
    let window = teacher.app.window();
    assert!(!window.get_can_command(), "nobody is chosen");
    let first = Line::open(&teacher, "LAB-01");
    let second = Line::open(&teacher, "LAB-02");
    assert_eq!(teacher.app.command_line_windows().len(), 2);
    first.run("hostname");
    second.run("whoami");
    first.waits_for("PC-01");
    second.waits_for("student2");
    assert!(!first.text().contains("student2"));

    // Asking again brings the same window back to the front.
    teacher.click("LAB-01");
    teacher.with_control_and_shift("t");
    assert_eq!(teacher.app.command_line_windows().len(), 2);
    assert_eq!(teacher.raised.get(), 1);
    assert_eq!(students[0].pc.open_shells(), 1);
    teacher.with_control("a");
    assert_eq!(teacher.chosen().len(), 2);
    assert!(!window.get_can_command(), "one at a time");
    teacher.close();
}

#[test]
fn the_kind_of_command_line_is_remembered() {
    let (teacher, students) = Teacher::with_class_as(Role::Admin, 2);
    let line = Line::open(&teacher, "LAB-01");
    line.click("PowerShell");
    line.waits_for(r"PS C:\Users\student1>");
    teacher.until("the first one has gone", || students[0].pc.open_shells() == 1);
    assert_eq!(teacher.handle().settings().run.shell, Shell::PowerShell);
    let other = Line::open(&teacher, "LAB-02");
    other.waits_for(r"PS C:\Users\student2>");
    assert_eq!(other.window.get_shell(), 1);
    teacher.close();
}

#[test]
fn text_is_marked_copied_and_pasted() {
    let (teacher, _students) = Teacher::with_class_as(Role::Admin, 1);
    let line = Line::open(&teacher, "LAB-01");
    let actor = teacher.stage.on(&line.window);
    line.run("echo one two three");
    line.waits_for("\none two three\n");
    let row = line.row_of("one two three");

    // A word with two clicks, and Ctrl+C.
    let (x, y) = line.place(5.0, row);
    actor.double_click(x, y);
    teacher.breathe();
    assert!(line.window.get_has_marked());
    line.with(Key::Control, "c");
    assert_eq!(*teacher.clipboard.borrow(), "two");
    assert!(!line.window.get_has_marked());
    assert!(!line.text().contains("^C"), "it was meant for this PC");

    // From one letter to another, over two lines.
    actor.drag(line.place(4.0, row - 1.0), line.place(3.0, row));
    teacher.breathe();
    line.with(Key::Control, "c");
    assert_eq!(*teacher.clipboard.borrow(), "sers\\student1>echo one two three\r\none");

    // One line only waits for Enter, wherever it was copied from.
    "echo pasted\r\n".clone_into(&mut teacher.clipboard.borrow_mut());
    line.with(Key::Control, "v");
    line.waits_for(">echo pasted");
    assert_eq!(line.window.get_pasted_lines(), 0);
    line.key(Key::Return);
    line.waits_for("\npasted\n");

    // Several would run at once, so somebody has to agree.
    "echo first\necho second\n".clone_into(&mut teacher.clipboard.borrow_mut());
    line.with(Key::Control, "v");
    assert_eq!(line.window.get_pasted_lines(), 2);
    line.click("Don't paste");
    assert_eq!(line.window.get_pasted_lines(), 0);
    line.with(Key::Control, "v");
    centre(&line.window, "Paste all of it");
    line.key(Key::Return);
    line.waits_for("\nfirst\n");
    line.waits_for(">echo second");
    assert_eq!(line.window.get_pasted_lines(), 0);

    // The keyboard is back with the command line.
    line.key(Key::Return);
    line.waits_for("\nsecond\n");
    String::new().clone_into(&mut teacher.clipboard.borrow_mut());
    line.with(Key::Control, "v");
    assert_eq!(line.window.get_toast(), "You haven't copied any text");
    teacher.close();
}

#[test]
fn long_output_arrives_whole_and_can_be_read_again() {
    let (teacher, _students) = Teacher::with_class_as(Role::Admin, 1);
    let line = Line::open(&teacher, "LAB-01");
    let actor = teacher.stage.on(&line.window);
    // Far more than may be on its way at once.
    line.run("count 20000");
    line.waits_for("\n20000\n");
    assert!(line.window.get_bar_size() < 0.05);
    assert_eq!(line.window.get_bar_place(), 1.0);

    let (x, y) = line.place(10.0, 10.0);
    actor.scroll(x, y, 60.0);
    teacher.breathe();
    assert!(!line.text().contains("20000\n"), "{}", line.text());
    assert_eq!(line.window.get_cursor_row(), -1);
    let before: u32 = line.text().lines().next().unwrap().parse().unwrap();
    teacher.stage.on(&line.window).holding(Key::Shift, |actor| actor.key(Key::PageUp));
    teacher.breathe();
    let after: u32 = line.text().lines().next().unwrap().parse().unwrap();
    assert_eq!(before - after, line.window.get_lines() as u32 - 1);

    // Whoever types wants to see it.
    line.type_text("dir");
    line.waits_for(">dir");
    assert_eq!(line.window.get_bar_place(), 1.0);
    teacher.close();
}

#[test]
fn a_larger_window_shows_more() {
    let (teacher, _students) = Teacher::with_class_as(Role::Admin, 1);
    let line = Line::open(&teacher, "LAB-01");
    let (columns, lines) = (line.window.get_columns(), line.window.get_lines());
    assert!(columns > 90 && lines > 20, "{columns} × {lines}");
    line.run("echo here");
    line.waits_for("\nhere\n");
    teacher.stage.show(&line.window, 1200.0, 800.0, 1.0).unwrap();
    assert!(line.window.get_columns() > columns && line.window.get_lines() > lines);
    line.run("echo and there");
    line.waits_for("\nhere\n");
    line.waits_for("\nand there\n");
    teacher.close();
}

#[test]
fn a_lost_connection_is_no_riddle() {
    let (teacher, mut students) = Teacher::with_class_as(Role::Admin, 1);
    let line = Line::open(&teacher, "LAB-01");
    let student = students.remove(0);
    teacher.runtime.block_on(student.node.stop());
    teacher.until("it says so", || line.window.get_over().contains("connection"));
    line.type_text("dir");
    line.key(Key::Return);
    teacher.until("it says why", || line.window.get_over().contains("can't be opened"));
    assert_eq!(line.window.get_over(), "It can't be opened: this PC is not connected.");
    teacher.close();
}
