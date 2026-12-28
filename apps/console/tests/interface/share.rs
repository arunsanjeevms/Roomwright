//! Showing a screen to the class: the teacher's own, or a student's.

use roomwright_console::ui::{DeskState, ShareStrip, SheetKind};
use rw_console::ShareLook;
use rw_proto::{InputEvent, MonitorChoice, ShareOptions};
use rw_student::StudentAction;
use slint::{ComponentHandle, Model};

use crate::{
    own_screen::is_monitor,
    teacher::{Student, Teacher, centre},
};

impl Student {
    /// How a shared screen appears here, if there is one.
    fn shared(&self) -> Option<ShareOptions> {
        self.pc.scene().shared.map(|shared| shared.options)
    }

    fn sees_monitor(&self, number: usize) -> bool {
        self.pc.shared_picture().is_some_and(|picture| is_monitor(number, &picture))
    }
}

impl Teacher {
    /// What the bar above the board says about the shared screen.
    fn bar(&self) -> String {
        self.app.window().get_share().text.into()
    }

    /// The strip on the shared monitor, if it is there to be seen.
    fn strip(&self) -> Option<ShareStrip> {
        self.app.strip().filter(|strip| strip.window().is_visible())
    }

    fn click_strip(&self, name: &str) {
        let strip = self.strip().expect("the strip is there");
        let width = strip.window().size().width.max(1) as f32;
        let actor = self.stage.show(&strip, width, 46.0, 1.0).unwrap();
        let (x, y) = centre(&strip, name);
        actor.click(x, y);
        self.breathe();
    }

    fn windows_out_of_the_picture(&self) -> usize {
        self.screen.kept_out.lock().unwrap().len()
    }
}

#[test]
fn the_teachers_screen_goes_to_everyone_and_back() {
    let (teacher, students) = Teacher::with_class(3);
    let window = teacher.app.window();
    teacher.with_control("d");
    assert_eq!(teacher.sheet(), SheetKind::Share);
    assert_eq!(window.get_share_audience(), "everyone (3)");
    let monitors: Vec<_> = window.get_share_monitors().iter().collect();
    assert_eq!(monitors, ["Monitor 1", "Monitor 2", "All monitors"]);
    teacher.pick("What to show", 1);
    teacher.click("In a window");
    teacher.click("Students can close it");
    teacher.click("Show");
    assert_eq!(teacher.sheet(), SheetKind::None, "{}", window.get_problem());

    teacher.until("everyone sees the second monitor", || {
        students.iter().all(|student| student.sees_monitor(1))
    });
    let options = students[0].shared().unwrap();
    assert!(!options.full_screen && options.can_close && options.whose.is_none());
    teacher.until("the bar says so", || teacher.bar() == "3 students see your screen");
    assert_eq!(teacher.strip().unwrap().get_text(), "3 students see your screen");
    // The main window and the strip. The first picture came after that.
    assert_eq!(teacher.windows_out_of_the_picture(), 2);
    assert!(teacher.screen.at_the_start.lock().unwrap().iter().all(|out| *out > 0));

    students[1].desk.student(StudentAction::CloseShared);
    let closed = "2 of 3 students see your screen · LAB-02 has closed it";
    teacher.until("the teacher can tell", || teacher.bar() == closed);
    teacher.click("LAB-02");
    teacher.click("Show the shared screen here too");
    teacher.until("it is back", || students[1].sees_monitor(1));
    teacher.until("the bar is happy", || teacher.bar() == "3 students see your screen");
    assert!(!teacher.sees("Show the shared screen here too"));

    teacher.click("Stop showing");
    teacher.until("it is gone", || students.iter().all(|student| student.shared().is_none()));
    teacher.until("Roomwright is an ordinary program again", || {
        teacher.windows_out_of_the_picture() == 0 && teacher.strip().is_none()
    });
    assert!(!window.get_share().on);

    // The next one looks the same.
    let look = ShareLook { full_screen: false, can_close: true, can_save: true, lock_input: false };
    assert_eq!(teacher.handle().settings().lesson.share, look);
    teacher.with_control("d");
    assert_eq!(window.get_share_audience(), "LAB-02", "someone is chosen this time");
    teacher.click("Show");
    teacher.until("one sees it", || students[1].sees_monitor(0));
    assert!(students[0].shared().is_none());
    assert_eq!(students[1].shared().map(|options| options.can_close), Some(true));
    teacher.close();
}

#[test]
fn a_student_may_use_the_teachers_screen_until_it_is_taken_back() {
    let (teacher, students) = Teacher::with_class(2);
    let input = || teacher.screen.input.lock().unwrap().clone();
    let act = |student: &Student, x| {
        student.desk.student(StudentAction::UseShared(InputEvent::Move { x, y: 9 }));
    };
    teacher.with_control("d");
    teacher.click("Show");
    teacher.until("both see it", || teacher.bar() == "2 students see your screen");
    teacher.click("LAB-01");
    teacher.click("Let them use my screen");
    teacher.until("the first one is told", || {
        students[0].shared().is_some_and(|options| options.can_control)
    });
    assert!(!students[1].shared().unwrap().can_control);
    let taken = "LAB-01 can use your mouse and keyboard";
    assert_eq!(teacher.bar(), format!("{taken} · 2 students see your screen"));
    assert_eq!(teacher.strip().unwrap().get_text(), taken);

    act(&students[1], 1);
    act(&students[0], 2);
    let first = (InputEvent::Move { x: 2, y: 9 }, MonitorChoice::Index(0));
    teacher.until("the pointer moves", || input() == [first]);

    teacher.click_strip("Take my mouse back");
    teacher.until("it is the teacher's again", || !teacher.app.window().get_share().taken);
    let released = (InputEvent::ReleaseAll, MonitorChoice::Primary);
    assert_eq!(input(), [first, released], "nothing stays pressed");
    teacher.until("the first one is told again", || {
        students[0].shared().is_some_and(|options| !options.can_control)
    });
    act(&students[0], 3);
    students[0].desk.student(StudentAction::RaiseHand(true));
    teacher.until("the hand is up", || teacher.app.window().get_audience().hands == 1);
    assert_eq!(input().len(), 2);

    // Without the strip, the bar above the board does the same.
    teacher.click_strip("Hide this strip");
    teacher.until("the strip is gone", || teacher.strip().is_none());
    teacher.click("Let them use my screen");
    teacher.until("it is back, because it matters now", || teacher.strip().is_some());
    teacher.until("the student has the mouse", || teacher.app.window().get_share().taken);
    teacher.click("Take my mouse back");
    teacher.until("it is back", || !teacher.app.window().get_share().taken);
    teacher.click_strip("Stop showing");
    teacher.until("it is over", || students.iter().all(|student| student.shared().is_none()));
    teacher.close();
}

#[test]
fn a_students_screen_goes_to_everyone_else() {
    let (teacher, students) = Teacher::with_class(3);
    let window = teacher.app.window();
    let for_class = || students[1].watching().for_class;
    // Whoever has searched for this student still means the whole class.
    teacher.fill("Find a student", "02");
    teacher.click("LAB-02");
    teacher.click("Show this screen to the class…");
    assert_eq!(teacher.sheet(), SheetKind::ShareTheirs);
    let title = (window.get_share_whose(), window.get_share_audience());
    assert_eq!(title, ("LAB-02".into(), "everyone else (2)".into()));
    assert_eq!(window.get_share_monitors().row_count(), 0, "one monitor is no choice");
    teacher.click("Show");

    let others = [&students[0], &students[2]];
    teacher.until("the others see it", || {
        others.iter().all(|student| student.pc.shared_picture().is_some())
    });
    assert_eq!(students[0].shared().unwrap().whose.as_deref(), Some("LAB-02"));
    teacher.until("the student is told", || for_class() == ["Ms Okonkwo"]);
    teacher.until("the bar says so", || teacher.bar() == "2 students see LAB-02's screen");
    assert!(window.get_share().theirs && !teacher.sees("Show this screen to the class…"));
    // Nothing on this PC is shown to anyone.
    assert!(teacher.strip().is_none() && teacher.windows_out_of_the_picture() == 0);

    // The close-up window can do it, too, and at once.
    teacher.click("Look at this screen");
    let look = teacher.app.look_window().unwrap();
    let actor = teacher.stage.show(&look, 1120.0, 760.0, 1.0).unwrap();
    teacher.until("the picture arrives", || look.get_state() == DeskState::Live);
    assert!(look.get_on_show());
    let (x, y) = centre(&look, "Stop showing this screen to the class");
    actor.click(x, y);
    teacher.until("it is over", || others.iter().all(|student| student.shared().is_none()));
    teacher.until("the student is told", || for_class().is_empty() && !look.get_on_show());
    let (x, y) = centre(&look, "Show this screen to the class");
    actor.click(x, y);
    teacher.until("it is back", || teacher.bar() == "2 students see LAB-02's screen");
    assert!(look.get_on_show());
    teacher.close();
}

#[test]
fn a_screen_that_holds_students_ends_with_everything_else() {
    let (teacher, students) = Teacher::with_class(1);
    let is_locked = || students[0].pc.is_locked();
    teacher.with_control("d");
    teacher.click("Lock mouse and keyboard while they watch");
    teacher.click("Show");
    teacher.until("the student has to watch", is_locked);
    let locked = "LAB-01 sees your screen · Their own mouse and keyboard are locked";
    teacher.until("the bar says so", || teacher.bar() == locked);
    teacher.with_control("b");
    teacher.until("the student can work", || !is_locked() && students[0].shared().is_none());

    // One beside their work holds nobody up, so it stays.
    teacher.with_control("d");
    teacher.click("Lock mouse and keyboard while they watch");
    teacher.click("Students can close it");
    teacher.click("Show");
    teacher.until("it is there", || teacher.bar() == "LAB-01 sees your screen");
    teacher.with_control("e");
    teacher.until("the screen is covered", || students[0].eyes_up().is_some());
    teacher.click("Give everything back");
    teacher.until("the cover is gone", || students[0].eyes_up().is_none());
    assert!(students[0].shared().is_some());
    teacher.close();
}

#[test]
fn a_close_up_stays_out_of_the_picture() {
    let (teacher, mut students) = Teacher::with_class(2);
    let gone = students.pop().unwrap();
    teacher.runtime.block_on(gone.node.stop());
    teacher.until("one is away", || teacher.desks()[1].state == DeskState::Offline);
    teacher.with_control("d");
    teacher.click("Show");
    let bar = "1 of 2 students sees your screen · LAB-02 isn't connected";
    teacher.until("the bar says who is missing", || teacher.bar() == bar);
    assert_eq!(teacher.windows_out_of_the_picture(), 2);
    let look = teacher.look_at("LAB-01");
    assert_eq!(teacher.windows_out_of_the_picture(), 3);
    drop(look);
    teacher.with_control("d");
    teacher.until("it is over", || students[0].shared().is_none());
    teacher.until("nothing is hidden", || teacher.windows_out_of_the_picture() == 0);
    teacher.close();
}
