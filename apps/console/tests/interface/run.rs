//! Looking after the PCs: opening things, programs, sound and power.

use jiff::Timestamp;
use roomwright_console::ui::{DeskState, ProgramRow, SheetKind};
use rw_proto::{Launch, PowerAction, RunCommand};
use rw_student::{Deed, News};
use slint::Model;
use tokio::net::UdpSocket;

use crate::teacher::{Student, Teacher};

impl Student {
    /// What was opened here, and with which options.
    fn opened(&self) -> Vec<(String, String)> {
        let opened = |command| match command {
            RunCommand::Open(Launch { what, arguments }) => Some((what, arguments)),
            _ => None,
        };
        self.pc.ran().into_iter().filter_map(opened).collect()
    }

    /// What is about to happen to this PC, as the student sees it.
    fn leaving(&self) -> Option<PowerAction> {
        self.pc.scene().leaving.map(|leaving| leaving.action)
    }
}

impl Teacher {
    fn programs(&self) -> Vec<ProgramRow> {
        self.app.window().get_programs().iter().collect()
    }

    fn program(&self, name: &str) -> Option<ProgramRow> {
        self.programs().into_iter().find(|row| row.name == name)
    }

    fn note(&self) -> String {
        self.app.window().get_programs_note().into()
    }

    /// What the bar above the board says about PCs that are counting down.
    fn leaving(&self) -> String {
        self.app.window().get_leaving().text.into()
    }

    fn log(&self) -> Vec<(String, String)> {
        let window = self.app.window();
        window.invoke_open(SheetKind::ActionLog);
        let rows = window.get_action_log();
        rows.iter().map(|row| (row.action.into(), row.outcome.into())).collect()
    }
}

#[test]
fn websites_and_programs_open_on_every_pc() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    teacher.click("Open…");
    assert_eq!(teacher.sheet(), SheetKind::Open);
    teacher.click("Open");
    assert_eq!(window.get_problem(), "Type what to open first.");
    teacher.fill("Website, program, document or folder", "example.org/maps");
    assert!(teacher.sees("Opens https://example.org/maps in the browser they usually use."));
    teacher.click("Open");
    assert_eq!(teacher.sheet(), SheetKind::None);
    let site = ("https://example.org/maps".to_owned(), String::new());
    teacher.until("it is open", || students.iter().all(|one| one.opened() == [site.clone()]));
    teacher.until("the teacher knows", || {
        teacher.toast() == "Opened example.org/maps for everyone (2)"
    });
    let news = News { from: "Ms Okonkwo".into(), deed: Deed::Opened(site.0.clone()) };
    teacher.until("the student knows", || students[1].pc.news().contains(&news));

    // With options, for one student.
    teacher.click("LAB-02");
    teacher.with_control("o");
    teacher.fill("Website, program, document or folder", "writer.exe");
    teacher.click("Start the program with options");
    teacher.main().type_text("/safe \"Plan B.rtf\"");
    teacher.click("Open");
    let writer = ("writer.exe".to_owned(), "/safe \"Plan B.rtf\"".to_owned());
    teacher.until("it is open", || students[1].opened().last() == Some(&writer));

    // Everything can be used again, and the last one comes first.
    teacher.with_control("o");
    teacher.pick("Use something from before", 0);
    teacher.click("Open");
    teacher.until("it is open twice", || {
        students[1].opened()[1..] == [writer.clone(), writer.clone()]
    });
    teacher.with_control("o");
    teacher.pick("Use something from before", 1);
    teacher.click("Open");
    teacher.until("the site is open again", || students[1].opened().last() == Some(&site));
    assert_eq!(students[0].opened().len(), 1);
    teacher.close();
}

#[test]
fn what_cant_be_opened_is_explained() {
    let (teacher, students) = Teacher::with_class(2);
    students[0].pc.break_down(Some("notes.txt can't be found"));
    teacher.with_control("o");
    teacher.fill("Website, program, document or folder", "notes.txt");
    teacher.click("Open");
    let toast = "It didn't work for LAB-01: notes.txt can't be found";
    teacher.until("the reason is there", || teacher.toast() == toast);
    teacher.until("the other has it", || students[1].opened().len() == 1);
    assert!(students[0].pc.news().is_empty(), "nothing has happened here");
    let log = teacher.log();
    let opened = "Opened something: notes.txt";
    assert!(log.contains(&(opened.into(), "Notes.txt can't be found".into())), "{log:?}");
    assert!(log.contains(&(opened.into(), "Done".into())), "{log:?}");
    teacher.close();
}

#[test]
fn programs_are_listed_and_closed() {
    let (teacher, students) = Teacher::with_class(2);
    teacher.click("Programs…");
    assert_eq!(teacher.sheet(), SheetKind::Programs);
    teacher.until("both have answered", || {
        teacher.note().is_empty() && !teacher.programs().is_empty()
    });
    let names = || teacher.programs().into_iter().map(|row| row.name).collect::<Vec<_>>();
    assert_eq!(names(), ["Star Hopper", "Writer"]);
    assert_eq!(teacher.program("Writer").unwrap().note, "LAB-01 and LAB-02");
    teacher.click("Also what works in the background");
    assert_eq!(names(), ["Star Hopper", "Writer", "Clipboard helper", "Windows Explorer"]);
    teacher.click("Also what works in the background");

    // Writer asks whether to save, so it is still there. Its button is the last one.
    teacher.click("Close");
    teacher.until("it asks", || teacher.note().starts_with("Writer is still open on 2 PCs"));
    assert!(teacher.program("Writer").unwrap().stubborn);
    teacher.click("Close without asking");
    teacher.until("it is closed", || teacher.note() == "Closed Writer for 2 students");
    assert_eq!(names(), ["Star Hopper"]);
    teacher.click("Close");
    teacher
        .until("the game is closed too", || teacher.note() == "Closed Star Hopper for 2 students");
    let closed = |force| {
        let command = RunCommand::Close { file: "writer.exe".into(), force };
        students.iter().all(|one| one.pc.ran().contains(&command))
    };
    assert!(closed(false) && closed(true));
    teacher.click("Done");
    assert_eq!(teacher.sheet(), SheetKind::None);
    let words = teacher.log().into_iter().map(|(action, _)| action).collect::<Vec<_>>();
    assert!(words.contains(&"Closed a program: writer.exe".into()), "{words:?}");
    assert!(words.contains(&"Closed a program without asking: writer.exe".into()), "{words:?}");
    teacher.close();
}

#[test]
fn everyone_looks_at_the_desktop_or_the_screensaver() {
    let (teacher, students) = Teacher::with_class(2);
    // Menus belong to Windows, so this is what their entries call.
    let window = teacher.app.window();
    let last = |command: RunCommand| {
        move |students: &[Student]| students.iter().all(|one| one.pc.ran().last() == Some(&command))
    };
    window.invoke_show_desktop();
    let is_done = last(RunCommand::ShowDesktop);
    teacher.until("the desktop shows", || is_done(&students));
    let toast = "Minimised the windows of everyone (2)";
    teacher.until("the teacher knows", || teacher.toast() == toast);
    let news = News { from: "Ms Okonkwo".into(), deed: Deed::ShowedDesktop };
    teacher
        .until("the students know", || students.iter().all(|one| one.pc.news() == [news.clone()]));

    for (on, toast) in [
        (true, "Started the screensaver of everyone (2)"),
        (false, "Ended the screensaver of everyone (2)"),
    ] {
        window.invoke_screensaver(on);
        let is_done = last(RunCommand::Screensaver(on));
        teacher.until("the screensaver is there or gone", || is_done(&students));
        teacher.until("the teacher knows", || teacher.toast() == toast);
    }
    teacher.close();
}

#[test]
fn the_sound_is_limited_until_the_teacher_lets_go() {
    let (teacher, students) = Teacher::with_class(2);
    let loudest = |limits: [Option<u8>; 2]| students.iter().map(|one| one.pc.loudest()).eq(limits);
    teacher.click("Sound…");
    teacher.click("Set it once");
    teacher.click("Set");
    let set = RunCommand::Volume(30);
    teacher.until("it is set", || students.iter().all(|one| one.pc.ran() == [set.clone()]));
    teacher
        .until("the teacher knows", || teacher.toast() == "Set the sound of everyone (2) to 30%");
    assert!(loudest([None, None]));

    teacher.click("Sound…");
    teacher.click("Limit it");
    teacher.click("Limit");
    teacher.until("both are limited", || loudest([Some(30), Some(30)]));
    // One of them has to be quiet.
    teacher.click("LAB-01");
    teacher.click("Up to 30%");
    teacher.click("Silence");
    teacher.click("Silence");
    teacher.until("one is silent", || loudest([Some(0), Some(30)]));
    assert!(teacher.sees("Silent"));
    teacher.click("Silent");
    teacher.click("End the silence");
    teacher.until("it is free again", || loudest([None, Some(30)]));
    assert!(teacher.sees("Sound…"), "nothing holds this student back");
    teacher.main().key(slint::platform::Key::Escape);
    teacher.until("nobody is chosen", || teacher.chosen().is_empty());
    assert!(teacher.sees("Sound…"), "not everyone is limited");
    teacher.close();
}

#[test]
fn a_countdown_shows_on_the_desks_and_can_be_called_off() {
    let (teacher, students) = Teacher::with_class(2);
    teacher.click("Power…");
    assert_eq!(teacher.sheet(), SheetKind::Power);
    teacher.pick("How long students see a countdown first", 3);
    // The button has the same words as the row that is chosen, and comes last.
    teacher.click("Shut down");
    assert_eq!(teacher.sheet(), SheetKind::None);
    let all_leave = || students.iter().all(|one| one.leaving() == Some(PowerAction::ShutDown));
    teacher.until("everyone sees the countdown", all_leave);
    teacher.until("the desks show it", || {
        let is_new = |left: &str| left == "2:00" || left.starts_with("1:5");
        teacher.desks().iter().all(|desk| is_new(&desk.leaving))
    });
    assert!(teacher.leaving().starts_with("2 PCs shut down in "), "{}", teacher.leaving());
    teacher.until("the teacher knows", || {
        teacher.toast() == "The countdown has started for everyone (2)"
    });

    // Whoever is chosen, this ends all of them.
    teacher.click("LAB-01");
    teacher.click("Call it off");
    teacher.until("nobody leaves", || students.iter().all(|one| one.leaving().is_none()));
    teacher.until("the bar is gone", || teacher.leaving().is_empty());
    assert!(teacher.desks().iter().all(|desk| desk.leaving.is_empty()));
    assert!(students.iter().all(|one| one.pc.went().is_empty()));

    // The time is kept for the next lesson.
    teacher.click("Power…");
    assert_eq!(teacher.app.window().get_power_wait(), 3);
    teacher.close();
}

#[test]
fn students_are_signed_out_at_once_if_the_teacher_wants() {
    let (teacher, students) = Teacher::with_class(2);
    teacher.click("LAB-02");
    teacher.click("Power…");
    teacher.click("Sign out");
    teacher.click("Also if something isn't saved");
    teacher.pick("How long students see a countdown first", 0);
    teacher.click("Sign out");
    let went = || students[1].pc.went() == [(PowerAction::SignOut, true)];
    teacher.until("the student is signed out", went);
    teacher.until("the teacher knows", || teacher.toast() == "Signing out LAB-02");
    assert!(students[0].pc.went().is_empty());
    assert_eq!(teacher.log()[0], ("Signed the student out".into(), "Done".into()));
    teacher.close();
}

#[test]
fn windows_may_refuse_after_the_countdown() {
    let (teacher, students) = Teacher::with_class(1);
    teacher.click("Power…");
    teacher.click("Hibernate");
    teacher.pick("How long students see a countdown first", 0);
    teacher.click("Hibernate");
    let refused = "It didn't work for LAB-01: this PC can't hibernate";
    teacher.until("the teacher knows", || teacher.toast() == refused);

    students[0].pc.break_down(Some("another shutdown is under way"));
    teacher.click("Power…");
    teacher.click("Restart");
    teacher.pick("How long students see a countdown first", 0);
    teacher.click("Restart");
    let stuck = "It didn't work for LAB-01: another shutdown is under way";
    teacher.until("the teacher knows that too", || teacher.toast() == stuck);
    teacher.until("nothing counts any more", || teacher.leaving().is_empty());
    teacher.close();
}

#[test]
fn a_pc_that_is_off_is_woken_from_its_desk() {
    let (teacher, mut students) = Teacher::with_class(2);
    let window = teacher.app.window();
    assert_eq!(window.get_asleep(), 0);
    let student = students.pop().unwrap();
    let address = student.node.address();
    teacher.runtime.block_on(student.node.stop());
    let desk = |teacher: &Teacher| teacher.desks()[1].clone();
    teacher.until("it is off", || desk(&teacher).state == DeskState::Offline);
    assert!(teacher.sees("Not connected"));
    // Its network card is still awake.
    let card = teacher.runtime.block_on(UdpSocket::bind(address)).unwrap();
    assert_eq!(window.get_asleep(), 1);

    teacher.click("LAB-01");
    assert!(!teacher.sees("Wake this PC"), "this one is on");
    teacher.click("LAB-02");
    teacher.click("Wake this PC");
    let mut heard = [0; 200];
    teacher.until("the card hears it", || card.try_recv(&mut heard.clone()).is_ok());
    let length = teacher.runtime.block_on(card.recv(&mut heard)).unwrap();
    assert!(heard[..length].ends_with(&[2, 0, 0, 0, 0, 2]));
    let toast = "Waking LAB-02. It can take a minute or two";
    teacher.until("the teacher knows", || teacher.toast() == toast);
    teacher.until("the desk says so", || desk(&teacher).state == DeskState::Starting);
    assert_eq!(desk(&teacher).note, "Waking up");
    let log = teacher.handle().actions(Timestamp::MIN, Timestamp::MAX, 1).unwrap();
    assert_eq!(log[0].record.action, "run.wake");
    teacher.close();
}
