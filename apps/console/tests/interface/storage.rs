//! Recordings that go to a storage outside, and events for another system.

use std::fs;

use jiff::{Timestamp, ToSpan};
use roomwright_console::{
    files::Wanted,
    storage::SecretFor,
    ui::{RecordingRow, SheetKind, StoreState},
};
use rw_cloud::PretendServer;
use rw_console::{
    ConsoleSettings, EventGroup, RecordedAs, RecordingEntry, Secret, SendingSettings, StorageKind,
    StorageSettings,
};
use rw_store::{RecordingIndex, SettingsFile};
use rw_student::StudentAction;
use slint::Model;
use tempfile::TempDir;

use crate::teacher::Teacher;

const SECRET: &str = "blue/whale+7";
const STORAGE_KIND: &str = "Send recordings to";
const SERVER_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";

/// A teacher who has recorded these students before, one hour after the other.
fn with_recordings(names: &[&str], settings: ConsoleSettings) -> Teacher {
    let folder = TempDir::new().unwrap();
    let settings = ConsoleSettings { display_name: "Ms Okonkwo".into(), ..settings };
    SettingsFile::new(folder.path().join("console.toml")).save(&settings).unwrap();
    let index = RecordingIndex::open(folder.path().join("recordings.redb")).unwrap();
    for (hours, name) in names.iter().enumerate() {
        let began = Timestamp::now().checked_sub((hours as i64 + 1).hours()).unwrap();
        let path = folder.path().join(format!("{name}.mp4"));
        fs::write(&path, vec![7; 4000]).unwrap();
        let entry = RecordingEntry {
            pc: [7; 32],
            name: (*name).into(),
            user: None,
            path,
            what: RecordedAs::Film,
            is_sealed: false,
            began: began.as_millisecond(),
            length: Some(60_000),
            bytes: 4000,
        };
        index.add(&entry).unwrap();
    }
    drop(index);
    Teacher::open_in(folder, false)
}

impl Teacher {
    fn rows(&self) -> Vec<RecordingRow> {
        self.app.window().get_recordings().iter().collect()
    }

    fn stored(&self) -> Vec<StoreState> {
        self.rows().iter().map(|row| row.stored).collect()
    }

    fn storage_note(&self) -> String {
        self.app.window().get_storage_note().into()
    }

    fn fill_in_s3(&self, server: &PretendServer) {
        self.pick(STORAGE_KIND, 1);
        self.fill("Address", &server.address(""));
        self.fill("Region", "eu-west-2");
        self.fill("Bucket", "hill-school");
        self.fill("Access key ID", "KEY1");
        self.fill("Secret access key", SECRET);
    }
}

fn server() -> PretendServer {
    let server = PretendServer::start();
    server.check_signatures("KEY1", &Secret::new(SECRET), "eu-west-2");
    server
}

#[test]
fn recordings_go_to_the_storage_that_the_teacher_sets_up() {
    let teacher = with_recordings(&["Amira", "Ben"], ConsoleSettings::default());
    let server = server();
    let window = teacher.app.window();
    teacher.shows_recordings();
    assert!(!teacher.sees("Send to storage"));
    teacher.click("Storage…");
    assert_eq!(teacher.sheet(), SheetKind::Storage);
    teacher.pick(STORAGE_KIND, 1);
    teacher.fill("Address", &server.address(""));
    teacher.click("Save");
    assert_eq!(teacher.problem(), "The name of the bucket is missing.");
    teacher.fill_in_s3(&server);
    teacher.fill("Secret access key", "red/whale");
    teacher.click("Try it");
    teacher.until("it has been refused", || !teacher.problem().is_empty());
    let problem = teacher.problem();
    assert!(problem.starts_with("It doesn't work yet: the server doesn't accept"), "{problem}");
    assert!(!teacher.handle().settings().sending.is_on(), "nothing is saved yet");
    teacher.fill("Secret access key", SECRET);
    teacher.click("Try it");
    teacher.until("it works", || teacher.storage_note().starts_with("It works."));
    assert_eq!(teacher.problem(), "");
    assert!(server.names().is_empty(), "the test file is gone again");

    teacher.click("Save");
    assert_eq!(teacher.sheet(), SheetKind::Recordings, "back to where it came from");
    assert_eq!(teacher.toast(), "New recordings are now sent to hill-school as well");
    let kept = teacher.kept_secrets.borrow()[&SecretFor::Storage].clone();
    assert_eq!(kept.secret, Secret::new(SECRET));
    let settings = fs::read_to_string(teacher.folder.path().join("console.toml")).unwrap();
    assert!(settings.contains("KEY1") && !settings.contains(SECRET), "{settings}");
    // Those from before only go if somebody wants it.
    assert_eq!(teacher.stored(), [StoreState::None; 2]);
    assert!(!window.get_recordings_here());
    window.invoke_choose_recording(1);
    teacher.click("Send to storage");
    teacher.until("one has arrived", || teacher.stored()[1] == StoreState::There);
    assert_eq!(teacher.stored()[0], StoreState::None);
    let note = teacher.rows()[1].note.to_string();
    assert!(note.ends_with("· also at hill-school"), "{note}");
    assert!(!window.get_recordings_here(), "it doesn't have to go again");
    assert_eq!((server.names().len(), window.get_storage_now().as_str()), (1, ""));

    // When the server has a problem, the teacher hears of it once and can try again.
    server.refuse(403);
    window.invoke_choose_recording(1);
    window.invoke_choose_recording(0);
    teacher.click("Send to storage");
    teacher.until("there is a problem", || window.get_storage_warns());
    assert_eq!(teacher.stored()[0], StoreState::Waiting);
    let now = window.get_storage_now().to_string();
    assert!(now.starts_with("1 recording isn't at hill-school yet: the server doesn't"), "{now}");
    assert!(teacher.toast().starts_with("Recordings can't be sent to the storage right now"));
    server.accept();
    teacher.click("Try again now");
    teacher.until("both are there", || teacher.stored() == [StoreState::There; 2]);
    assert!(!window.get_storage_warns() && window.get_storage_now().is_empty());
}

#[test]
fn a_password_is_only_used_for_the_account_it_was_typed_for() {
    let teacher = with_recordings(&["Amira"], ConsoleSettings::default());
    let (server, window) = (server(), teacher.app.window());
    window.invoke_open(SheetKind::Storage);
    teacher.fill_in_s3(&server);
    teacher.click("Only what I choose");
    teacher.click("Leave room for others: at most");
    teacher.fill("Kilobytes in a second", "3");
    teacher.click("Save");
    assert!(teacher.problem().starts_with("The speed can be"), "{}", teacher.problem());
    teacher.fill("Kilobytes in a second", "9000");
    teacher.click("Save");
    assert_eq!(teacher.sheet(), SheetKind::None);
    assert_eq!(teacher.toast(), "Recordings can now be sent to hill-school");
    let settings = || teacher.handle().settings().sending;
    assert_eq!((settings().since, settings().storage.fastest), (None, Some(9000)));

    window.invoke_open(SheetKind::Storage);
    assert!(window.get_storage_secret() && window.get_storage_form().which == 1);
    teacher.fill("Access key ID", "KEY2");
    teacher.until("another account needs its own", || !window.get_storage_secret());
    teacher.click("Save");
    assert_eq!(teacher.problem(), "The password or secret key is missing.");
    // Leaving asks once, then nothing has changed.
    teacher.click("Cancel");
    assert_eq!(teacher.problem(), "Your changes aren't saved. Cancel once more to drop them.");
    teacher.click("Cancel");
    assert_eq!((teacher.sheet(), settings().storage.user.as_str()), (SheetKind::None, "KEY1"));

    // Switched off, nothing about the account stays.
    window.invoke_open(SheetKind::Storage);
    window.set_storage_form(roomwright_console::ui::StorageForm::default());
    teacher.click("Save");
    assert_eq!(teacher.toast(), "Recordings now stay here");
    assert_eq!(settings(), SendingSettings::default());
    assert!(teacher.kept_secrets.borrow()[&SecretFor::Storage].secret.is_empty());
}

#[test]
fn an_sftp_server_has_to_be_confirmed() {
    let storage = StorageSettings {
        kind: Some(StorageKind::Sftp),
        address: "127.0.0.1:9".into(),
        user: "room12".into(),
        server_key: SERVER_KEY.into(),
        ..StorageSettings::default()
    };
    let sending = SendingSettings { since: None, storage };
    let settings = ConsoleSettings { sending, ..ConsoleSettings::default() };
    let teacher = with_recordings(&["Amira"], settings);
    let window = teacher.app.window();
    window.invoke_open(SheetKind::Storage);
    let form = window.get_storage_form();
    assert!(form.confirmed && form.server_key.starts_with("SHA256:"), "{}", form.server_key);
    // Another server has another key, which nobody has seen yet.
    teacher.fill("Server", "127.0.0.1:1");
    teacher.until("the key is forgotten", || !window.get_storage_form().confirmed);
    assert_eq!(window.get_storage_form().server_key, "");
    teacher.fill("Password", SECRET);
    teacher.click("Save");
    assert_eq!(teacher.problem(), "Nobody has confirmed yet that this is the right server.");
    teacher.click("Ask the server");
    teacher.until("nobody has answered", || !window.get_storage_asking());
    assert_eq!(teacher.problem(), "The server didn't answer: the server can't be reached.");

    teacher.click("Key file");
    teacher.picks.replace(vec![teacher.folder.path().join("room12")]);
    teacher.click("Choose…");
    assert_eq!(teacher.asked_for.borrow().as_slice(), [Wanted::KeyFile]);
    assert!(window.get_storage_form().key_file.ends_with("room12"));
}

#[test]
fn another_system_hears_what_the_teacher_allows() {
    let (teacher, students) = Teacher::with_class(1);
    let (server, window) = (PretendServer::start(), teacher.app.window());
    let state = || window.get_events_now().to_string();
    window.invoke_open(SheetKind::Events);
    teacher.click("Tell another system what happens here");
    teacher.fill("Web address", "http://school.example/room");
    teacher.click("Make one up");
    let secret = window.get_events_secret().to_string();
    assert!(secret.starts_with("whsec_"));
    teacher.click("Copy");
    assert_eq!(*teacher.clipboard.borrow(), secret);
    teacher.click("Save");
    assert!(teacher.problem().starts_with("The address has to begin with https://"));
    teacher.fill("Web address", &server.address("/room"));
    teacher.click("Send a test event");
    teacher.until("it works", || window.get_events_note().starts_with("It works."));
    let told = |kind: &str| {
        let kind = format!("\"type\":\"{kind}\"");
        server.heard().iter().filter(|it| it.text().contains(&kind)).count()
    };
    assert_eq!(told("test"), 1);
    teacher.click("Save");
    assert_eq!(teacher.problem(), "Choose at least one kind of event.");
    teacher.click("Hands and answers");
    teacher.click("Save");
    assert_eq!(teacher.sheet(), SheetKind::None);
    assert_eq!(teacher.toast(), "The other system hears about events from now on");
    assert_eq!(teacher.handle().settings().feed.groups, [EventGroup::Hands]);
    let kept = teacher.kept_secrets.borrow()[&SecretFor::Events].clone();
    assert_eq!((kept.purpose, kept.secret.text()), (server.address("/room"), secret.as_str()));
    assert_eq!(window.get_events_secret(), "");

    students[0].desk.student(StudentAction::RaiseHand(true));
    teacher.until("the hand is told", || told("hand.raised") == 1);
    window.invoke_open(SheetKind::Events);
    teacher.until("the dialog says so", || state().starts_with("The last event was told today"));
    server.refuse(500);
    students[0].desk.student(StudentAction::RaiseHand(false));
    teacher.until("there is a problem", || window.get_events_warns());
    assert!(state().starts_with("1 event is waiting: the server has a problem"), "{}", state());

    teacher.click("Tell another system what happens here");
    teacher.click("Save");
    assert_eq!(teacher.toast(), "Nothing is told any more");
    assert_eq!(teacher.handle().settings().feed.groups, [EventGroup::Hands]);
    teacher.until("nothing waits any more", || teacher.handle().feed().waiting == 0);
}
