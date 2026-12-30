//! A history that several consoles share: its dialog, and what it tells about all of them.

use std::fs;

use jiff::Timestamp;
use roomwright_console::{
    storage::SecretFor,
    ui::{LogRow, ReportState, SheetKind},
};
use rw_cloud::{PretendDatabase, SharedAction, SharedHistory, SharedNote, SharedPc};
use rw_console::{HistorySettings, Secret};
use rw_proto::{PublicKey, Role, UsageNote, Used};
use slint::{ComponentHandle, Model, platform::Key};

use crate::teacher::Teacher;

const PASSWORD: &str = "blue whale";
const SHARE: &str = "Share the history with other consoles";

fn password() -> Secret {
    Secret::new(PASSWORD)
}

impl Teacher {
    fn fill_in_database(&self, database: &PretendDatabase) {
        self.fill("Server", &database.settings().address);
        self.fill("Database", "roomwright");
        self.fill("User name", "roomwright");
        self.fill("Password", PASSWORD);
    }

    fn history_now(&self) -> String {
        self.app.window().get_history_now().into()
    }

    /// Shares the history as if somebody had filled in the dialog before.
    fn share_with(&self, database: &PretendDatabase) {
        let database = database.settings();
        let settings = HistorySettings { is_on: true, database, ..HistorySettings::default() };
        self.handle().set_history(settings, Some(password())).unwrap();
        let is_there = || {
            let state = self.handle().history();
            state.arrived.is_some() && state.waiting == 0
        };
        self.until("the first entries are there", is_there);
    }

    fn log_rows(&self) -> Vec<LogRow> {
        self.app.window().get_action_log().iter().collect()
    }
}

/// What a colleague's console in another room has sent there.
fn colleague(database: &PretendDatabase) {
    let mut history = SharedHistory::open(&database.settings(), &password()).unwrap();
    let pc = PublicKey([9; 32]);
    let named =
        SharedPc { pc, name: "ART-01".into(), desk: "LAB-01".into(), room: "Art room".into() };
    history.tell_pcs(&[named]).unwrap();
    let began = Timestamp::now().as_millisecond() - 3_600_000;
    let used = Used::Program {
        name: "Paint".into(),
        file: "paint.exe".into(),
        front: 240_000,
        active: 200_000,
    };
    let note = UsageNote { user: "zoe".into(), began, ended: began + 300_000, used };
    history.add_notes(&[SharedNote { pc, number: 1, note }]).unwrap();
    let action = SharedAction {
        at: began,
        number: 1,
        teacher: "Mr Diaz".into(),
        target: "ART-01".into(),
        action: "help.lock".into(),
        detail: String::new(),
        refused: None,
    };
    history.add_actions(&PublicKey([8; 32]), &[action]).unwrap();
}

#[test]
fn a_teacher_shares_the_history() {
    let teacher = Teacher::new();
    let database = PretendDatabase::start(&password());
    let window = teacher.app.window();
    window.invoke_open(SheetKind::History);
    assert_eq!((teacher.history_now(), window.get_history_password()), (String::new(), false));
    teacher.click(SHARE);
    teacher.click("Save");
    assert_eq!(teacher.problem(), "The address is missing.");
    teacher.fill_in_database(&database);
    teacher.fill("Password", "red whale");
    teacher.click("Try it");
    teacher.until("it has been refused", || !teacher.problem().is_empty());
    let wrong = "It doesn't work yet: the user name or the password is wrong.";
    assert_eq!(teacher.problem(), wrong);
    teacher.fill("Password", PASSWORD);
    teacher.click("Try it");
    teacher.until("it works", || window.get_history_note() == "It works.");
    assert_eq!(teacher.problem(), "");
    assert!(!teacher.handle().settings().history.is_on, "nothing is saved yet");

    let visits = database.visits();
    teacher.click("Save");
    assert_eq!(teacher.sheet(), SheetKind::None, "it doesn't have to be tried again");
    assert_eq!(teacher.toast(), "This console shares its history from now on");
    let kept = teacher.kept_secrets.borrow()[&SecretFor::History].clone();
    assert_eq!(kept.secret, password());
    let settings = fs::read_to_string(teacher.folder.path().join("console.toml")).unwrap();
    assert!(settings.contains("[history") && !settings.contains(PASSWORD), "{settings}");
    teacher.until("it comes by itself", || database.visits() > visits);
    let done = || database.actions().iter().any(|it| it[1] == "history.change");
    teacher.until("the change itself is there", || {
        teacher.handle().share_history_now();
        done()
    });

    window.invoke_open(SheetKind::History);
    assert!(window.get_history_password());
    teacher.until("everything is there", || {
        teacher.history_now().starts_with("Everything is there, as of today at")
    });
    database.refuse("53100", "could not extend file");
    teacher.handle().note("teacher.add", "Mr Diaz", "");
    teacher.until("there is a problem", || {
        if !window.get_history_warns() {
            teacher.handle().share_history_now();
        }
        window.get_history_warns()
    });
    let now = teacher.history_now();
    assert!(now.starts_with("1 entry is waiting here: the server's drive is full. It is"), "{now}");
    let toast = "The shared history isn't up to date: the server's drive is full";
    assert_eq!(teacher.toast(), toast);
    database.accept();
    teacher.click("Try again now");
    teacher.until("it goes on", || !window.get_history_warns());

    teacher.click(SHARE);
    teacher.click("Save");
    assert_eq!(teacher.toast(), "This console's history stays here from now on");
    assert!(!teacher.handle().settings().history.is_on);
    teacher.close();
}

#[test]
fn a_server_that_is_off_can_be_saved_all_the_same() {
    let teacher = Teacher::new();
    let window = teacher.app.window();
    let database = PretendDatabase::start(&password());
    database.refuse("57P03", "the database system is starting up");
    window.invoke_open(SheetKind::History);
    teacher.click(SHARE);
    teacher.fill_in_database(&database);
    teacher.click("Save");
    teacher.until("it doesn't work", || !teacher.problem().is_empty());
    let problem = teacher.problem();
    assert_eq!(
        problem,
        "It doesn't work yet: the server is just starting or stopping. Save once more to keep \
         it like this anyway."
    );
    assert_eq!(teacher.sheet(), SheetKind::History);
    // Something else than what was tried isn't saved without another try.
    teacher.fill("Database", "history");
    teacher.click("Save");
    assert_eq!(teacher.problem(), "");
    teacher.until("it was tried again", || teacher.problem() == problem);
    teacher.click("Save");
    assert_eq!(teacher.sheet(), SheetKind::None);
    assert_eq!(teacher.handle().settings().history.database.database, "history");
    database.accept();
    teacher.until("it works by and by", || {
        teacher.handle().share_history_now();
        teacher.handle().history().problem.is_none() && teacher.handle().history().waiting == 0
    });
    teacher.close();
}

#[test]
fn a_certificate_belongs_to_one_server() {
    let teacher = Teacher::new();
    let window = teacher.app.window();
    let database = rw_console::DatabaseSettings {
        address: "db.school.example".into(),
        database: "roomwright".into(),
        user: "roomwright".into(),
        certificate: "AB:CD".into(),
    };
    let settings = HistorySettings { database, ..HistorySettings::default() };
    teacher.handle().set_history(settings, Some(password())).unwrap();
    window.invoke_open(SheetKind::History);
    assert!(teacher.sees("This is the right server") && window.get_history_form().confirmed);
    teacher.click("This is the right server");
    teacher.click("Try it");
    assert_eq!(teacher.problem(), "Say whether this is the right server first.");
    teacher.fill("Server", "db.elsewhere.example");
    teacher.until("it is unknown", || window.get_history_form().certificate.is_empty());
    assert!(!teacher.sees("This is the right server"));
    assert!(!window.get_history_password(), "and it doesn't get the password");
    teacher.click("Cancel");
    assert_eq!(teacher.handle().settings().history.database.certificate, "AB:CD");
    teacher.close();
}

#[test]
fn the_log_shows_what_colleagues_did() {
    let (teacher, students) = Teacher::with_class(1);
    let window = teacher.app.window();
    window.invoke_open(SheetKind::ActionLog);
    assert!(!teacher.sees("All consoles"), "nobody else is there");
    teacher.main().key(Key::Escape);
    assert_eq!(teacher.sheet(), SheetKind::None);

    let database = PretendDatabase::start(&password());
    colleague(&database);
    teacher.share_with(&database);
    window.invoke_open(SheetKind::ActionLog);
    assert_eq!(teacher.log_rows().len(), 1);
    teacher.click("All consoles");
    teacher.until("both are there", || teacher.log_rows().len() == 2);
    let rows = teacher.log_rows();
    let words = |row: &LogRow| [row.who.to_string(), row.pc.to_string(), row.action.to_string()];
    assert_eq!(words(&rows[0]), ["Ms Okonkwo", "LAB-01", "Showed the screen on the board"]);
    assert_eq!(words(&rows[1]), ["Mr Diaz", "ART-01", "Locked the mouse and keyboard"]);
    assert!(teacher.sees("What was done at every console that shares its history."));

    database.refuse("57P03", "");
    teacher.click("This console");
    assert_eq!((teacher.log_rows().len(), teacher.problem()), (1, String::new()));
    teacher.click("All consoles");
    teacher.until("it can't be read", || !teacher.problem().is_empty());
    let problem = "The action log could not be read: the server is just starting or stopping.";
    assert_eq!((teacher.problem().as_str(), teacher.log_rows().len()), (problem, 0));
    drop(students);
    teacher.close();
}

#[test]
fn reports_can_be_about_every_console() {
    let (teacher, students) = Teacher::with_class_as(Role::Admin, 1);
    let reports = teacher.reports();
    assert!(!teacher.reads(&reports, "All consoles"));
    let database = PretendDatabase::start(&password());
    colleague(&database);
    teacher.share_with(&database);
    teacher.until("there is a choice", || reports.get_has_others());
    assert_eq!(reports.get_state(), ReportState::NeverAsked);

    teacher.press(&reports, "All consoles");
    let rows = || crate::reports::first_cells(&reports);
    teacher.until("the colleague's PC is in it", || rows() == ["Paint"]);
    let note = reports.get_note();
    assert!(note.starts_with("1 program · as of "), "{note}");
    teacher.take(&reports, "What each row is", "By PC");
    // Every room may have a PC with this name.
    teacher.until("with its room", || rows() == ["LAB-01 (Art room)"]);
    teacher.take(&reports, "Whose PCs", "Those chosen in the room");
    teacher.until("it isn't one of ours", || reports.get_state() == ReportState::Empty);
    teacher.take(&reports, "Whose PCs", "All PCs");
    teacher.until("it is back", || rows().len() == 1);

    // Deleting tells that the shared ones go as well.
    teacher.press(&reports, "What the PCs note…");
    teacher.press(&reports, "Delete all notes…");
    let warning = "Every note about these PCs is deleted, here, on the PCs and in the shared \
                   history, and can't be brought back. PCs that are off follow when they are back.";
    assert!(teacher.reads(&reports, warning));
    teacher.press(&reports, "Cancel");

    teacher.handle().set_history(HistorySettings::default(), None).unwrap();
    teacher.until("only this console is left", || !reports.get_has_others());
    teacher.until("and has no notes", || reports.get_state() == ReportState::NeverAsked);
    assert_eq!(reports.get_from_where(), 0);
    reports.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
    drop(students);
    teacher.close();
}
