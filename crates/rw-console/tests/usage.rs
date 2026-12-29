//! Notes about how PCs are used, from the student's session to the console's reports.

mod common;

use std::time::Duration;

use common::{Student, Teacher, connected, eventually};
use jiff::Timestamp;
use rw_console::{ConsoleEvent, LinkState, RequestError};
use rw_proto::{
    Command, PublicKey, Refusal, Role, ScreenState, SiteDetail, UsageCommand, UsageNote,
    UsageSettings, UsageState, Used,
};
use rw_student::Deed;

const ALL: UsageSettings =
    UsageSettings { programs: true, sites: SiteDetail::Pages, processes: true, keep_days: 30 };
const NAMES: UsageSettings = UsageSettings { sites: SiteDetail::Names, ..ALL };

fn notes(teacher: &Teacher) -> Vec<UsageNote> {
    let mut notes = Vec::new();
    teacher.handle.read_usage(0..i64::MAX, |collected| notes.push(collected.note)).unwrap();
    notes
}

/// Lets a little time pass on the student's PC and reads what it has noted until there
/// is something like this.
async fn collect(
    teacher: &Teacher,
    student: &Student,
    what: &str,
    check: impl Fn(&Used) -> bool,
) -> UsageNote {
    for _ in 0..200 {
        // Whatever is younger than a minute isn't worth a note yet.
        student.pc.let_pass(Duration::from_secs(61));
        teacher.handle.collect_usage();
        tokio::time::sleep(Duration::from_millis(50)).await;
        if let Some(note) = notes(teacher).into_iter().find(|note| check(&note.used)) {
            return note;
        }
    }
    panic!("gave up waiting for {what}, but there was {:#?}", notes(teacher));
}

async fn wait_for_state(
    teacher: &mut Teacher,
    pc: PublicKey,
    what: &str,
    check: impl Fn(&UsageState) -> bool,
) -> UsageState {
    let handle = teacher.handle.clone();
    let is_it = |event: &ConsoleEvent| {
        *event == ConsoleEvent::UsageChanged && handle.usage_state(&pc).is_some_and(|it| check(&it))
    };
    teacher.wait_for(what, is_it).await;
    teacher.handle.usage_state(&pc).unwrap()
}

fn is_program(used: &Used, wanted: &str) -> bool {
    matches!(used, Used::Program { file, .. } if file == wanted)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_noted_until_an_administrator_wants_it() {
    let (mut teacher, student, key) = connected(Role::Admin).await;
    let state = wait_for_state(&mut teacher, key, "the first news", |_| true).await;
    assert!(state.settings.is_off() && state.problem.is_none());
    assert_eq!(state.most, SiteDetail::Names);
    assert_eq!(student.pc.scene().notes, None);
    student.pc.open_page("https://atlas.example/rivers?user=amira", "Rivers");

    teacher.handle.set_usage(ALL, 100).unwrap();
    // The enrolment file didn't allow more than names.
    wait_for_state(&mut teacher, key, "the change", |state| state.settings == NAMES).await;
    let shown = student.pc.scene().notes.unwrap();
    assert_eq!((shown.from.as_str(), shown.settings), ("Ms Okonkwo", NAMES));
    assert_eq!(shown.readers, ["Ms Okonkwo"]);
    let is_told = || student.pc.news().iter().any(|news| news.deed == Deed::KeepsNotes(NAMES));
    assert!(is_told());

    let site =
        collect(&teacher, &student, "a site", |used| matches!(used, Used::Site { .. })).await;
    assert_eq!(site.user, "student1");
    let Used::Site { site, page, front, active } = site.used else { unreachable!() };
    assert_eq!((site.as_str(), page), ("atlas.example", None));
    assert!(front > 0 && front == active);
    collect(&teacher, &student, "the browser", |used| is_program(used, "browser.exe")).await;
    collect(&teacher, &student, "a visit", |used| matches!(used, Used::Pc { arrived: true, .. }))
        .await;
    let process = |used: &Used| matches!(used, Used::Process { file, .. } if file == "writer.exe");
    collect(&teacher, &student, "a process", process).await;
    // Both sides know that notes were read, but not each time that somebody asked.
    let log = teacher.handle.actions(Timestamp::MIN, Timestamp::MAX, 10).unwrap();
    let logged: Vec<&str> = log.iter().map(|action| action.record.action.as_str()).collect();
    assert_eq!(logged, ["usage.read", "usage.configure"]);
    let is_saved = || teacher.handle.settings().reports.waiting.is_empty();
    eventually("nobody has to be told any more", is_saved).await;

    teacher.handle.set_usage(UsageSettings::default(), 100).unwrap();
    wait_for_state(&mut teacher, key, "no more notes", |state| state.settings.is_off()).await;
    assert_eq!(student.pc.scene().notes, None);
    assert_eq!(student.pc.news().last().unwrap().deed, Deed::KeepsNoNotes);
    let Student { node, folder, .. } = student;
    node.stop().await;
    let log = rw_store::ActionLog::open(folder.path().join("actions.redb")).unwrap();
    let log = log.between(Timestamp::MIN, Timestamp::MAX, 10).unwrap();
    let logged: Vec<&str> = log.iter().map(|action| action.record.action.as_str()).collect();
    assert_eq!(logged, ["usage.configure", "usage.read", "usage.configure"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pages_are_noted_only_if_the_enrolment_allows_it() {
    let mut teacher = Teacher::start(None).await;
    let mut file = teacher.enrolment(Role::Admin);
    file.may_note_pages = true;
    let student = Student::start(1, vec![file.into()]).await;
    let key = student.node.public_key();
    student.pc.open_page("https://atlas.example/rivers?user=amira#deep", "Rivers");
    teacher.handle.set_usage(ALL, 100).unwrap();
    // It has never been here before, and hears of it all the same.
    teacher.handle.add_by_address(student.address()).await.unwrap();
    wait_for_state(&mut teacher, key, "the change", |state| state.settings == ALL).await;
    let site =
        collect(&teacher, &student, "a site", |used| matches!(used, Used::Site { .. })).await;
    let Used::Site { page: Some(page), .. } = site.used else { panic!("{site:?}") };
    assert_eq!(
        (page.address.as_str(), page.title.as_str()),
        ("https://atlas.example/rivers", "Rivers")
    );

    // Whatever is in a private window stays there.
    student.pc.make_private(true);
    student.pc.open_page("https://secret.example/", "Secret");
    student.pc.open_program("Star Hopper", "starhopper.exe");
    collect(&teacher, &student, "the game", |used| is_program(used, "starhopper.exe")).await;
    assert!(!format!("{:?}", notes(&teacher)).contains("secret"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_an_administrator_decides_and_a_viewer_reads_nothing() {
    let (mut teacher, _student, key) = connected(Role::Teacher).await;
    wait_for_state(&mut teacher, key, "the first news", |_| true).await;
    // It doesn't even ask, but would once the PC has another enrolment.
    teacher.handle.set_usage(NAMES, 100).unwrap();
    assert_eq!(teacher.handle.settings().reports.waiting, [key]);
    for command in [UsageCommand::Configure(NAMES), UsageCommand::Forget] {
        let refused = teacher.handle.request(&key, Command::Usage(command)).await;
        assert_eq!(refused, Err(RequestError::Refused(Refusal::NeedsRole(Role::Admin))));
    }
    assert!(teacher.handle.usage_state(&key).unwrap().settings.is_off());
    let read = Command::Usage(UsageCommand::Read { log: 0, after: 0 });
    assert!(teacher.handle.request(&key, read.clone()).await.is_ok());

    let (viewer, student, key) = connected(Role::Viewer).await;
    let refused = viewer.handle.request(&key, read).await;
    assert_eq!(refused, Err(RequestError::Refused(Refusal::NeedsRole(Role::Teacher))));
    assert_eq!(viewer.handle.role(&key), Some(Role::Viewer));
    drop(student);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn notes_wait_for_a_console_and_survive_a_restart() {
    let (mut teacher, student, key) = connected(Role::Admin).await;
    teacher.handle.set_usage(NAMES, 100).unwrap();
    wait_for_state(&mut teacher, key, "the change", |state| state.settings == NAMES).await;
    collect(&teacher, &student, "Writer", |used| is_program(used, "writer.exe")).await;
    let before = notes(&teacher).len();

    // The PC goes off. It has written down what it knew by then.
    let off = student.switch_off().await;
    let student = off.switch_on().await;
    teacher.handle.add_by_address(student.address()).await.unwrap();
    teacher.wait_for_link(key, LinkState::Online).await;
    assert!(student.pc.scene().notes.is_some());
    student.pc.open_program("Atlas", "atlas.exe");
    collect(&teacher, &student, "Atlas", |used| is_program(used, "atlas.exe")).await;
    assert!(notes(&teacher).len() > before);
    // Nothing comes twice.
    let all = notes(&teacher);
    for note in &all {
        assert_eq!(all.iter().filter(|other| *other == note).count(), 1, "{note:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_notes_can_be_deleted_also_where_nobody_is_listening() {
    let (mut teacher, student, key) = connected(Role::Admin).await;
    teacher.handle.set_usage(NAMES, 100).unwrap();
    wait_for_state(&mut teacher, key, "the change", |state| state.settings == NAMES).await;
    collect(&teacher, &student, "Writer", |used| is_program(used, "writer.exe")).await;
    let off = student.switch_off().await;
    teacher.wait_for_link(key, LinkState::Offline).await;

    teacher.handle.forget_usage().unwrap();
    assert!(notes(&teacher).is_empty());
    assert_eq!(teacher.handle.settings().reports.to_forget, [key]);
    let student = off.switch_on().await;
    student.pc.open_program("Atlas", "atlas.exe");
    teacher.handle.add_by_address(student.address()).await.unwrap();
    collect(&teacher, &student, "Atlas", |used| is_program(used, "atlas.exe")).await;
    assert!(teacher.handle.settings().reports.to_forget.is_empty());
    let settings = teacher.handle.settings().reports;
    assert_eq!((settings.notes, settings.keep_days), (Some(NAMES), 100));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_locked_pc_is_left_and_nobody_is_noted_after_signing_out() {
    let (mut teacher, student, key) = connected(Role::Admin).await;
    teacher.handle.set_usage(NAMES, 100).unwrap();
    wait_for_state(&mut teacher, key, "the change", |state| state.settings == NAMES).await;
    collect(&teacher, &student, "Writer", |used| is_program(used, "writer.exe")).await;
    student.pc.change_status(|status| {
        (status.user, status.screen) = (None, ScreenState::NoUser);
    });
    let is_gone = |event: &ConsoleEvent| matches!(event, ConsoleEvent::Status { status, .. } if status.user.is_none());
    teacher.wait_for("nobody", is_gone).await;
    student.pc.let_pass(Duration::from_secs(400));
    tokio::time::sleep(Duration::from_millis(200)).await;
    teacher.handle.collect_usage();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let notes = notes(&teacher);
    assert!(notes.iter().all(|note| note.user == "student1"), "{notes:#?}");
}
