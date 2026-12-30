//! Clicks through the installer the way a person does, drawn off-screen, on a PC that
//! only exists here.

mod common;

use std::fs;

use common::{FromTeachers, MOMENT, Pretend, Shown};
use i_slint_backend_testing::ElementHandle;
use roomwright_setup::window::{Page, SetupWindow};
use rw_proto::Role;
use rw_ui::offscreen::Stage;

fn stage() -> Stage {
    Stage::set_up().unwrap()
}

/// Where the middle of something with this label is, if it can be seen.
fn find(window: &SetupWindow, label: &str) -> Option<(f32, f32)> {
    let found = ElementHandle::find_by_accessible_label(window, label).next()?;
    let (at, size) = (found.absolute_position(), found.size());
    Some((at.x + size.width / 2.0, at.y + size.height / 2.0))
}

fn click(stage: &Stage, shown: &Shown, label: &str) {
    let actor = stage.show(&shown.window, 580.0, 500.0, 1.0).unwrap();
    let (x, y) = find(&shown.window, label).unwrap_or_else(|| panic!("there is no {label:?}"));
    actor.click(x, y);
    actor.wait(MOMENT);
}

fn sees(shown: &Shown, text: &str) -> bool {
    ElementHandle::find_by_accessible_label(&shown.window, text).next().is_some()
}

#[test]
fn a_teacher_installs_the_console() {
    let stage = stage();
    let shown = Shown::open(Pretend::default(), false, None, false);
    assert_eq!(shown.window.get_page(), Page::Choose);
    click(&stage, &shown, "A teacher");
    click(&stage, &shown, "Back");
    assert_eq!(shown.window.get_page(), Page::Choose);
    click(&stage, &shown, "A teacher");
    click(&stage, &shown, "Put a shortcut on the desktop");
    click(&stage, &shown, "Install");
    assert_eq!(shown.window.get_page(), Page::Working);
    // Nothing can be pressed twice.
    click(&stage, &shown, "Installing…");
    click(&stage, &shown, "Back");
    shown.catch_up();
    assert_eq!(shown.window.get_page(), Page::Done);
    click(&stage, &shown, "Open the practice class");
    assert_eq!(shown.done(), ["teacher", "practice", "leave"]);
}

#[test]
fn what_is_there_already_is_updated() {
    let stage = stage();
    let teacher = Pretend { teacher: Some("0.1.0"), ..Default::default() };
    let shown = Shown::open(teacher, false, None, false);
    assert_eq!(shown.window.get_page(), Page::Teacher);
    click(&stage, &shown, "Update");
    shown.catch_up();
    click(&stage, &shown, "Open Roomwright");
    assert_eq!(shown.done(), ["teacher, desktop", "console", "leave"]);

    // Nobody has to look for the enrolment file again.
    let student = Pretend { student: Some("0.1.0"), ..Default::default() };
    let shown = Shown::open(student, false, None, false);
    assert_eq!(shown.window.get_page(), Page::Student);
    click(&stage, &shown, "Update");
    shown.catch_up();
    assert_eq!(shown.done(), ["administrator", "leave"]);
}

#[test]
fn a_students_pc_needs_a_file_and_an_administrator() {
    let (stage, teachers) = (stage(), FromTeachers::new());
    let picks = Some(teachers.file("lab.rwenrol", Role::Teacher, 24));
    let shown = Shown::open(Pretend { picks, ..Default::default() }, false, None, false);
    click(&stage, &shown, "Students");
    assert!(!sees(&shown, "Ms Okonkwo, Room 12"));
    click(&stage, &shown, "Install");
    assert_eq!((shown.window.get_page(), shown.done().len()), (Page::Student, 0));

    click(&stage, &shown, "Choose the enrolment file");
    shown.catch_up();
    let enrolment = shown.window.get_enrolment();
    assert_eq!(enrolment.school, "Hill Road School");
    assert!(enrolment.also.contains("camera") && !enrolment.also.contains("page"));
    click(&stage, &shown, "Install");
    shown.catch_up();
    // An installer with more rights goes on from here.
    assert_eq!(shown.done(), ["administrator lab.rwenrol", "leave"]);
}

#[test]
fn whoever_is_asked_can_refuse() {
    let (stage, teachers) = (stage(), FromTeachers::new());
    let file = teachers.file("lab.rwenrol", Role::Admin, 24);
    let pc = Pretend { problem: Some("nobody agreed"), ..Default::default() };
    let shown = Shown::open(pc, true, Some(file), false);
    click(&stage, &shown, "Install");
    shown.catch_up();
    assert_eq!(shown.window.get_page(), Page::Student);
    assert!(sees(&shown, "Nothing was changed: nobody agreed."));
    assert_eq!(shown.done(), ["administrator lab.rwenrol"]);
}

#[test]
fn an_administrator_goes_on_right_away() {
    let (stage, teachers) = (stage(), FromTeachers::new());
    let file = teachers.file("lab.rwenrol", Role::Viewer, 24);
    let warning = "The Windows firewall has no rule for Roomwright.";
    let pc = Pretend { is_administrator: true, warning, ..Default::default() };
    let shown = Shown::open(pc.clone(), true, Some(file.clone()), true);
    assert_eq!(shown.window.get_page(), Page::Working);
    shown.catch_up();
    assert_eq!(shown.window.get_page(), Page::Done);
    assert!(sees(&shown, "This PC is LAB-07, 10.0.4.17.") && sees(&shown, warning));
    click(&stage, &shown, "Close");
    assert_eq!(shown.done(), ["student lab.rwenrol", "leave"]);

    // If it comes back without more rights, it doesn't ask over and over.
    let shown = Shown::open(Pretend { is_administrator: false, ..pc }, true, Some(file), true);
    assert_eq!((shown.window.get_page(), shown.done().len()), (Page::Student, 0));
}

#[test]
fn files_that_cant_be_used_are_explained() {
    let (stage, teachers) = (stage(), FromTeachers::new());
    let good = teachers.file("good.rwenrol", Role::Teacher, 24);
    let old = teachers.file("old.rwenrol", Role::Teacher, -1);
    let pc = |picks: Option<_>| Pretend { picks, ..Default::default() };
    let shown = Shown::open(pc(Some(old)), true, Some(good.clone()), false);
    assert!(!shown.window.get_file().is_empty());
    click(&stage, &shown, "Choose the enrolment file");
    shown.catch_up();
    assert!(shown.window.get_file().is_empty());
    let problem = shown.window.get_problem();
    assert!(problem.starts_with("“old.rwenrol” can't be used: ") && problem.contains("expired"));

    // Whoever changes their mind keeps what they had.
    let shown = Shown::open(pc(None), true, Some(good), false);
    click(&stage, &shown, "Choose the enrolment file");
    shown.catch_up();
    assert!(!shown.window.get_file().is_empty());
}

#[test]
fn the_file_on_the_same_stick_is_taken_by_itself() {
    let (stage, teachers) = (stage(), FromTeachers::new());
    teachers.file("lab.rwenrol", Role::Teacher, 24);
    fs::write(teachers.folder().join("notes.txt"), "?").unwrap();
    let pc = Pretend { beside: Some(teachers.folder()), ..Default::default() };
    let shown = Shown::open(pc.clone(), false, None, false);
    assert!(shown.window.get_file().is_empty());
    click(&stage, &shown, "Students");
    assert!(sees(&shown, "Ms Okonkwo, Room 12"));
    assert!(!Shown::open(pc, true, None, false).window.get_file().is_empty());
}

/// Whatever the window says has to fit into it.
#[test]
fn nothing_is_cut_off() {
    let (stage, teachers) = (stage(), FromTeachers::new());
    let file = teachers.file("lab.rwenrol", Role::Teacher, 24);
    let problem = "this is a reason that needs more than one line, because Windows says a lot \
                   about files that it can't write";
    let pc = Pretend { problem: Some(problem), student: Some("0.1.0"), ..Default::default() };
    let shown = Shown::open(pc, true, Some(file), false);
    click(&stage, &shown, "Update");
    shown.catch_up();
    let button = |label| find(&shown.window, label).unwrap().1;
    stage.show(&shown.window, 580.0, 500.0, 1.0).unwrap();
    assert!(button("Update") < 490.0 && button("Update") > 450.0, "{}", button("Update"));
    let notice = format!("Nothing was changed: {problem}.");
    assert!(button(&notice) < 430.0, "{}", button(&notice));
}
