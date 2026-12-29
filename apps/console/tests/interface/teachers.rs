//! Several teachers at one PC: the list of them, their passwords, and who is teaching.

use std::{cell::RefCell, path::Path, rc::Rc, time::Duration};

use i_slint_backend_testing::ElementHandle;
use roomwright_console::{
    profiles::{FIRST, Profile, Profiles},
    sign_in::SignIn,
    ui::{LogRow, SheetKind, SignInWindow, TeacherRow},
};
use rw_console::ConsoleSettings;
use rw_store::SettingsFile;
use rw_ui::offscreen::Stage;
use slint::{Model, platform::Key};
use tempfile::TempDir;

use crate::teacher::{Teacher, centre};

const PASSWORD: &str = "blue whale 7";

impl Teacher {
    fn colleagues(&self) -> Vec<Profile> {
        Profiles::new(self.folder.path()).list().unwrap()
    }

    fn teacher_rows(&self) -> Vec<TeacherRow> {
        self.app.window().get_teachers().iter().collect()
    }

    fn told(&self, words: &str) {
        self.until(words, || self.toast() == words);
    }

    fn type_twice(&self, first: &str, password: &str, again: &str) {
        self.fill(first, password);
        self.fill("The same password again", again);
    }
}

fn settings_in(folder: &Path) -> ConsoleSettings {
    SettingsFile::new(folder.join("console.toml")).load().unwrap().value
}

#[test]
fn a_colleague_gets_a_room_of_their_own_for_the_same_pcs() {
    let (teacher, _students) = Teacher::with_class(2);
    let window = teacher.app.window();
    teacher.click("LAB-02");
    window.invoke_rename("Zoë Lind".into());
    teacher.main().key(Key::Escape);
    window.invoke_open(SheetKind::Teachers);
    assert!(teacher.sees("Teachers on this PC") && teacher.sees("Ms Okonkwo"));
    let rows = teacher.teacher_rows();
    assert_eq!((rows.len(), rows[0].note.as_str()), (1, "You, without a password"));
    // There is nobody else, and nothing to keep anyone out.
    assert!(!window.get_can_sign_out() && !teacher.sees("Sign out"));

    teacher.click("Add a teacher…");
    teacher.fill("Name of the teacher", "ms okonkwo");
    teacher.click("Add this teacher");
    assert!(window.get_problem().contains("already"), "{}", window.get_problem());
    teacher.fill("Name of the teacher", "Mr Lind");
    teacher.type_twice("Password for this teacher", "short", "short");
    teacher.click("Add this teacher");
    assert_eq!(window.get_problem(), "Use at least 8 characters for the password.");
    teacher.type_twice("Password for this teacher", PASSWORD, "blue whale 8");
    teacher.click("Add this teacher");
    assert_eq!(window.get_problem(), "The two passwords aren't the same.");
    assert_eq!(teacher.colleagues().len(), 1);
    teacher.fill("The same password again", PASSWORD);
    teacher.click("Add this teacher");
    teacher.told("Mr Lind can sign in here now");
    assert!(window.get_problem().is_empty() && !window.get_teachers_adding());

    let lind = teacher.colleagues().remove(1);
    assert!(lind.has_password && lind.name == "Mr Lind");
    let profiles = Profiles::new(teacher.folder.path());
    let theirs = settings_in(&profiles.folder(lind.id));
    let names: Vec<_> = theirs.pcs.iter().map(|pc| pc.label().to_owned()).collect();
    assert_eq!(names, ["LAB-01", "Zoë Lind"]);
    assert!(theirs.rules.library.is_some());
    let own = profiles.open(FIRST, "").unwrap().public();
    assert_eq!(profiles.open(lind.id, PASSWORD).unwrap().public(), own);
    // One open door is enough for a stranger, and the window says so.
    assert!(window.get_teachers_unlocked().starts_with("Ms Okonkwo has no password"));
    assert!(window.get_can_sign_out() && teacher.sees("Sign out"));

    // A second one, without the plan and without a password.
    teacher.click("Add a teacher…");
    teacher.fill("Name of the teacher", "Dr Adler");
    teacher.click("Start with a copy of my seating plan");
    teacher.click("Add this teacher");
    teacher.told("Dr Adler can sign in here now");
    let adler = teacher.colleagues().into_iter().find(|it| it.name == "Dr Adler").unwrap();
    let theirs = settings_in(&profiles.folder(adler.id));
    assert!(theirs.pcs.len() == 2 && theirs.pcs.iter().all(|pc| pc.nickname.is_none()));

    // Whoever leaves takes everything with them.
    teacher.click("Remove Dr Adler");
    assert!(profiles.folder(adler.id).exists());
    teacher.click("Remove");
    teacher.told("Dr Adler is no longer on this PC");
    assert!(!profiles.folder(adler.id).exists());
    assert!(!teacher.sees("Remove Ms Okonkwo"));
    teacher.click("Close");
    window.invoke_open(SheetKind::ActionLog);
    for text in ["Added a teacher", "Removed a teacher"] {
        let is_it = |row: LogRow| row.action.contains(text);
        assert!(window.get_action_log().iter().any(is_it), "{text}");
    }
    teacher.close();
}

#[test]
fn your_own_password_takes_the_old_one_to_change() {
    let (teacher, _students) = Teacher::with_class(1);
    let window = teacher.app.window();
    let profiles = Profiles::new(teacher.folder.path());
    window.invoke_open(SheetKind::Teachers);
    teacher.click("Set a password for Ms Okonkwo");
    assert!(!teacher.sees("The password you have now"));
    teacher.type_twice("New password", PASSWORD, PASSWORD);
    teacher.click("Save password");
    teacher.told("Ms Okonkwo has a password now");
    assert!(profiles.is_password(FIRST, PASSWORD).unwrap());
    assert!(!profiles.is_password(FIRST, "").unwrap());
    assert_eq!(teacher.teacher_rows()[0].note, "You, with a password");

    // A passer-by at an open console can't change it.
    teacher.click("New password for Ms Okonkwo");
    teacher.fill("The password you have now", "a guess of theirs");
    teacher.type_twice("New password", "green turtle 8", "green turtle 8");
    teacher.click("Save password");
    let refused = "That isn't the password you have now.";
    teacher.until("it is refused", || window.get_problem() == refused);
    assert!(profiles.is_password(FIRST, PASSWORD).unwrap());
    teacher.click("Take the password off");
    teacher.until("it is done", || !window.get_teachers_busy());
    assert!(window.get_problem() == refused && profiles.is_password(FIRST, PASSWORD).unwrap());

    teacher.fill("The password you have now", PASSWORD);
    teacher.click("Take the password off");
    teacher.told("Ms Okonkwo has no password now");
    assert!(profiles.is_password(FIRST, "").unwrap());
    teacher.click("Close");
    window.invoke_sign_out();
    assert!(teacher.app.signs_out());
    teacher.close();
}

#[test]
fn the_practice_class_has_one_teacher() {
    let teacher = Teacher::open(Vec::new(), true);
    let window = teacher.app.window();
    assert!(!window.get_has_teachers() && !window.get_can_sign_out());
    teacher.close();
}

/// Presses what has this name.
fn click(stage: &Stage, window: &SignInWindow, name: &str) {
    stage.on(window).picture().unwrap();
    let (x, y) = centre(window, name);
    stage.on(window).click(x, y);
}

fn sees(stage: &Stage, window: &SignInWindow, name: &str) -> bool {
    stage.on(window).picture().unwrap();
    ElementHandle::find_by_accessible_label(window, name).next().is_some()
}

#[test]
fn whoever_teaches_signs_in_with_their_own_password() {
    let folder = TempDir::new().unwrap();
    let profiles = Profiles::new(folder.path());
    let identity = profiles.open(FIRST, "").unwrap();
    let named =
        |name: &str| ConsoleSettings { display_name: name.into(), ..ConsoleSettings::default() };
    SettingsFile::new(folder.path().join("console.toml")).save(&named("Ms Okonkwo")).unwrap();
    let lind = profiles.add(&identity, &named("Mr Lind"), Some(PASSWORD)).unwrap();
    profiles.remember(lind.id);

    let stage = Stage::set_up().unwrap();
    let opened = Rc::<RefCell<Option<(u32, bool)>>>::default();
    let sign_in = SignIn::new(profiles.clone(), profiles.list().unwrap(), {
        let opened = Rc::clone(&opened);
        let own = identity.public();
        move |id, identity| *opened.borrow_mut() = Some((id, identity.public() == own))
    })
    .unwrap();
    let window = sign_in.window();
    stage.show(window, 420.0, 400.0, 1.0).unwrap();
    // Whoever was here last is chosen, and can type right away.
    assert!(sees(&stage, window, "Who is teaching?") && window.get_chosen() == 1);
    let try_password = |password: &str| {
        stage.on(window).type_text(password);
        stage.on(window).key(Key::Return);
        assert!(window.get_busy());
        stage.wait(Duration::from_millis(60));
        assert!(!window.get_busy());
    };
    try_password("blue whale 8");
    assert_eq!(window.get_problem(), "That isn't the password.");
    assert!(opened.borrow().is_none() && window.get_password().is_empty());
    try_password(PASSWORD);
    assert!(window.get_problem().is_empty());
    assert_eq!(*opened.borrow(), Some((lind.id, true)));
    assert!(window.get_password().is_empty());

    // Whoever clicks on a name or uses the arrow keys can type as well.
    let adler = profiles.add(&identity, &named("Dr Adler"), Some("red kite 1234")).unwrap();
    let sign_in = SignIn::new(profiles.clone(), profiles.list().unwrap(), |_, _| ()).unwrap();
    let window = sign_in.window();
    stage.show(window, 420.0, 400.0, 1.0).unwrap();
    let types = |text: &str| {
        // What happens to the keyboard happens with the next picture.
        let _ = stage.on(window).picture();
        stage.wait(Duration::from_millis(20));
        window.set_password("".into());
        stage.on(window).type_text(text);
        window.get_password() == text
    };
    assert!(window.get_chosen() == 2 && types("a"));
    click(&stage, window, "Dr Adler");
    assert!(window.get_chosen() == 1 && types("b"));
    click(&stage, window, "Open");
    stage.wait(Duration::from_millis(60));
    assert!(!window.get_problem().is_empty() && types("c") && window.get_problem().is_empty());
    stage.on(window).key(Key::UpArrow);
    assert_eq!(window.get_chosen(), 0);
    assert!(!types("d"), "there is no password to type");
    stage.on(window).key(Key::DownArrow);
    assert!(window.get_chosen() == 1 && types("e"));
    profiles.remove(adler.id).unwrap();

    // Another one needs only a click.
    let sign_in = SignIn::new(profiles.clone(), profiles.list().unwrap(), {
        let opened = Rc::clone(&opened);
        move |id, _| *opened.borrow_mut() = Some((id, true))
    })
    .unwrap();
    let window = sign_in.window();
    stage.show(window, 420.0, 400.0, 1.0).unwrap();
    click(&stage, window, "Ms Okonkwo");
    assert!(!sees(&stage, window, "Password") && window.get_chosen() == 0);
    click(&stage, window, "Open");
    stage.wait(Duration::from_millis(60));
    assert_eq!(*opened.borrow(), Some((FIRST, true)));
    assert_eq!(profiles.latest(), FIRST);
}
