//! Tells a made-up system on this PC what happens in the room.

mod common;

use common::{Student, Teacher, connected, eventually};
use jiff::Timestamp;
use rw_cloud::PretendServer;
use rw_console::{EventGroup, FeedSettings, KnownPc};
use rw_link::Identity;
use rw_proto::{
    Command, HelpCommand, Hold, Letter, LetterKind, MessageId, PublicKey, Role, TalkCommand,
};
use rw_student::StudentAction;
use serde_json::Value;

fn settings(groups: &[EventGroup]) -> FeedSettings {
    FeedSettings { is_on: true, groups: groups.to_vec() }
}

/// Tells this server about these groups from now on.
fn tell(teacher: &Teacher, server: &PretendServer, groups: &[EventGroup]) {
    let secret = rw_cloud::new_secret().unwrap();
    teacher.handle.set_feed(settings(groups), &server.address("/hook"), Some(secret)).unwrap();
}

fn heard(server: &PretendServer) -> Vec<Value> {
    let heard = server.heard();
    heard.iter().map(|it| serde_json::from_slice(&it.body).unwrap()).collect()
}

fn kinds(server: &PretendServer) -> Vec<String> {
    heard(server).iter().map(|event| event["type"].as_str().unwrap().to_owned()).collect()
}

async fn wait_for(server: &PretendServer, kind: &str) -> Value {
    eventually(kind, || kinds(server).iter().any(|other| other == kind)).await;
    heard(server).into_iter().rfind(|event| event["type"] == kind).unwrap()
}

async fn class() -> (Teacher, Student, PublicKey) {
    let (teacher, student, key) = connected(Role::Teacher).await;
    let change = |pc: &mut KnownPc| {
        pc.nickname = Some("Léa".into());
        pc.group = vec!["Year 8".into(), "Set 2".into()];
    };
    teacher.handle.change_settings(|all| all.pcs.iter_mut().for_each(change)).unwrap();
    (teacher, student, key)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn events_say_what_happened_where() {
    let (teacher, student, _) = class().await;
    let server = PretendServer::start();
    tell(&teacher, &server, &EventGroup::ALL);
    student.desk.student(StudentAction::RaiseHand(true));
    let event = wait_for(&server, "hand.raised").await;
    assert_eq!((&event["school"], &event["console"]), (&"Hill Road".into(), &"Ms Okonkwo".into()));
    let pc = &event["pc"];
    assert_eq!((&pc["name"], &pc["label"]), (&"LAB-01".into(), &"Léa".into()));
    assert_eq!(pc["group"], serde_json::json!(["Year 8", "Set 2"]));
    assert_eq!(pc["user"], "student1");
    assert!(event["id"].as_str().unwrap().starts_with("evt_"));
    assert!(event["at"].as_str().unwrap().ends_with('Z'));
    student.desk.student(StudentAction::RaiseHand(false));
    wait_for(&server, "hand.lowered").await;

    teacher.handle.note("console.password", "Ms Okonkwo", "new");
    let event = wait_for(&server, "teacher.action").await;
    let details = &event["details"];
    assert_eq!(
        (&details["action"], &details["outcome"]),
        (&"console.password".into(), &"done".into())
    );
    assert_eq!(event["pc"], Value::Null);

    student.node.stop().await;
    wait_for(&server, "pc.disconnected").await;
    let state = teacher.handle.feed();
    assert!(state.told.is_some() && state.problem.is_none() && state.lost == 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_outside_reads_what_a_teacher_writes_to_students() {
    let (teacher, _student, key) = class().await;
    let server = PretendServer::start();
    tell(&teacher, &server, &EventGroup::ALL);
    let kind = LetterKind::Message { keep_open: false, lock_input: false };
    let letter = Letter { id: MessageId(1), text: "See me after class".into(), kind };
    let send = Command::Talk(TalkCommand::Send(letter));
    teacher.handle.request(&key, send).await.unwrap();
    let eyes_up = Hold { lock_input: false, eyes_up: Some("See me now".into()) };
    teacher.handle.request(&key, Command::Help(HelpCommand::Hold(eyes_up))).await.unwrap();
    teacher.handle.note("run.open", "LAB-01", "example.org");
    let told = || {
        let events = heard(&server);
        let actions = events.iter().filter(|event| event["type"] == "teacher.action");
        actions
            .map(|event| (event["details"]["action"].clone(), event["details"]["detail"].clone()))
            .collect::<Vec<_>>()
    };
    let expected = [("talk.message", ""), ("help.eyes-up", ""), ("run.open", "example.org")];
    let expected = expected.map(|(action, detail)| (action.into(), detail.into()));
    eventually("all three are told", || told() == expected).await;
    assert!(server.heard().iter().all(|it| !it.text().contains("See me")));
    // The console's own log has it.
    let log = teacher.handle.actions(Timestamp::MIN, Timestamp::MAX, 9).unwrap();
    assert!(log.iter().any(|it| it.record.detail == "See me after class"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_what_was_chosen_is_told() {
    let (teacher, student, _) = class().await;
    let server = PretendServer::start();
    tell(&teacher, &server, &[EventGroup::Actions]);
    student.desk.student(StudentAction::RaiseHand(true));
    student.desk.student(StudentAction::RaiseHand(false));
    teacher.handle.note("console.password", "Ms Okonkwo", "new");
    wait_for(&server, "teacher.action").await;
    assert!(kinds(&server).iter().all(|kind| kind == "teacher.action"), "{:?}", kinds(&server));

    // Afterwards it hears nothing at all, not even what was still waiting.
    server.refuse(500);
    teacher.handle.note("one", "", "");
    // One that is on its way already would still arrive.
    eventually("it was refused", || teacher.handle.feed().problem.is_some()).await;
    assert_eq!(teacher.handle.feed().waiting, 1);
    let kept = teacher.handle.feed_secret();
    teacher.handle.set_feed(FeedSettings::default(), &kept.purpose, None).unwrap();
    eventually("it is forgotten", || teacher.handle.feed().waiting == 0).await;
    server.accept();
    let count = server.heard().len();
    teacher.handle.note("two", "", "");
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(server.heard().len(), count);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn events_wait_on_the_disk_until_they_are_taken() {
    let teacher = Teacher::start(None).await;
    let server = PretendServer::start();
    server.refuse(503);
    tell(&teacher, &server, &[EventGroup::Actions]);
    for name in ["one", "two", "three"] {
        teacher.handle.note(name, "", "");
    }
    let state = || teacher.handle.feed();
    eventually("they wait", || state().waiting == 3 && state().problem.is_some()).await;
    assert_eq!(state().told, None);
    let kept = teacher.handle.feed_secret();

    let Teacher { console, handle, folder, .. } = teacher;
    drop(handle);
    console.stop().await;
    server.accept();
    let teacher = Teacher::resume(folder, Identity::generate().unwrap(), None).await;
    assert_eq!(teacher.handle.feed().waiting, 3);
    let before = server.heard().len();
    teacher.handle.set_feed_secret(kept);
    eventually("nothing waits any more", || teacher.handle.feed().waiting == 0).await;
    let events = heard(&server);
    let names: Vec<_> = events[before..].iter().map(|it| it["details"]["action"].clone()).collect();
    assert_eq!(names, ["one", "two", "three"]);
    // The first one has kept its number, so the other side can tell that it's the same.
    assert_eq!(events[0]["id"], events[before]["id"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_is_not_understood_does_not_stop_the_others() {
    let teacher = Teacher::start(None).await;
    let server = PretendServer::start();
    server.refuse_times(422, 3);
    tell(&teacher, &server, &[EventGroup::Actions]);
    teacher.handle.note("odd", "", "");
    teacher.handle.note("fine", "", "");
    eventually("the other one is told", || {
        heard(&server).last().is_some_and(|it| it["details"]["action"] == "fine")
    })
    .await;
    eventually("nothing waits", || teacher.handle.feed().waiting == 0).await;
    assert_eq!((server.heard().len(), teacher.handle.feed().lost), (4, 1));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_address_can_be_tried() {
    let teacher = Teacher::start(None).await;
    let server = PretendServer::start();
    let secret = rw_cloud::new_secret().unwrap();
    teacher.handle.try_feed(&server.address("/hook"), &secret).await.unwrap();
    let heard = &server.heard()[0];
    let event: Value = serde_json::from_slice(&heard.body).unwrap();
    assert_eq!(event["type"], "test");
    assert_eq!(heard.header("webhook-id"), event["id"].as_str());
    server.refuse(404);
    let error = teacher.handle.try_feed(&server.address("/hook"), &secret).await.unwrap_err();
    assert_eq!(error, "the server doesn't know this place: Not today.");
    let error = teacher.handle.try_feed("http://school.example/", &secret).await.unwrap_err();
    assert!(error.contains("https://"), "{error}");
}
