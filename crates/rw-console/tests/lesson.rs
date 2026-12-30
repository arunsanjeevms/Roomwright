//! A real console and real student PCs, talking over real connections on this
//! computer. Only the screens are made up.

mod common;

use std::{net::SocketAddr, path::Path, time::Duration};

use common::{PATIENCE, Student, Teacher, eventually};
use rw_console::{AddError, ConsoleEvent, LinkState, RequestError};
use rw_link::{Identity, LinkOptions, Token};
use rw_media::{Applied, Canvas};
use rw_proto::{
    Capabilities, Codec, Command, Hello, LookCommand, MonitorChoice, Reply, Role, StreamId,
    ToConsole, ToStudent, ViewOptions, WallOptions, decode, encode, frame::Channel,
};
use rw_store::{ActionLog, Outcome, SettingsFile};
use rw_student::{EnrolledConsole, StudentSettings};
use tempfile::TempDir;
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};

const WALL: WallOptions = WallOptions {
    stream: StreamId(1),
    monitor: MonitorChoice::Primary,
    interval_ms: 100,
    max_width: 320,
    max_height: 200,
    quality: 70,
};

fn log(folder: &Path) -> Vec<(String, String, String, Outcome)> {
    let log = ActionLog::open(folder.join("actions.redb")).unwrap();
    let all = log.between(jiff::Timestamp::MIN, jiff::Timestamp::MAX, 100).unwrap();
    all.into_iter()
        .map(|logged| logged.record)
        .map(|r| (r.actor, r.target, r.action, r.outcome))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_enrolled_pc_joins_shows_its_screen_and_tells_the_student() {
    let mut teacher = Teacher::start(None).await;
    let student = Student::start(7, vec![teacher.enrolment(Role::Teacher).into()]).await;
    let key = student.node.public_key();
    assert!(student.settings().consoles[0].token.is_some());

    teacher.handle.add_by_address(student.address()).await.unwrap();
    teacher.wait_for_link(key, LinkState::Online).await;
    let settings = teacher.handle.settings();
    let known = settings.pc(&key).expect("the PC is remembered");
    assert_eq!((known.name.as_str(), &known.address), ("LAB-07", &Some(student.address())));
    eventually("the used token is deleted", || student.settings().consoles[0].token.is_none())
        .await;

    let status = |event: &ConsoleEvent| matches!(event, ConsoleEvent::Status { status, .. } if status.user.as_deref() == Some("student7"));
    teacher.wait_for("who is signed in", status).await;
    student.sees("a console is connected", |w| w.connected == ["Ms Okonkwo"]).await;
    assert!(student.pc.watching().on_wall.is_empty());

    teacher.handle.set_wall(&key, Some(WALL));
    let mut canvas = Canvas::new(320 * 200);
    for _ in 0..3 {
        let (from, packet) = teacher.next_picture(WALL.stream).await;
        assert_eq!(from, key);
        let applied = canvas.apply(&packet).unwrap();
        assert_eq!(
            applied,
            Applied::Updated,
            "packet {} {:.60}",
            packet.sequence,
            format!("{:?}", packet.payload)
        );
    }
    let frame = canvas.frame().unwrap();
    assert_eq!((frame.width, frame.height), (320, 180), "the shape of the screen is kept");
    student.sees("they are on the wall", |w| w.on_wall == ["Ms Okonkwo"]).await;

    // Looking closely is something else, and the student can tell.
    let view = ViewOptions {
        stream: StreamId(2),
        monitor: MonitorChoice::Primary,
        max_fps: 20,
        max_width: 1280,
        max_height: 720,
        quality: 80,
        codec: Codec::Jpeg,
        for_class: false,
    };
    let open = Command::Look(LookCommand::OpenView(view));
    assert_eq!(teacher.handle.request(&key, open).await, Ok(Reply::Done));
    let mut close_up = Canvas::new(1280 * 720);
    for _ in 0..5 {
        let (_, packet) = teacher.next_picture(view.stream).await;
        assert_ne!(close_up.apply(&packet).unwrap(), Applied::NeedsRefresh);
    }
    student.sees("someone looks closely", |w| w.close_up == ["Ms Okonkwo"]).await;

    let shot = Command::Look(LookCommand::Snapshot(MonitorChoice::Primary));
    let Ok(Reply::Snapshot(jpeg)) = teacher.handle.request(&key, shot).await else {
        panic!("a picture was expected");
    };
    assert_eq!(rw_media::jpeg::decode(&jpeg, 1280 * 720).unwrap().width, 1280);

    let close = Command::Look(LookCommand::CloseView(view.stream));
    assert_eq!(teacher.handle.request(&key, close).await, Ok(Reply::Done));
    teacher.handle.set_wall(&key, None);
    student.sees("nobody is watching", |w| w.on_wall.is_empty() && w.close_up.is_empty()).await;

    // Both sides kept a record. Close them first, because the log is locked.
    let (teacher_folder, student_folder) = (teacher.folder, student.folder);
    student.node.stop().await;
    drop(teacher.handle);
    teacher.console.stop().await;
    let ours = log(teacher_folder.path());
    let theirs = log(student_folder.path());
    for action in ["look.wall.start", "look.view.open", "look.snapshot", "look.view.close"] {
        let entry = |who: &str, target: &str| {
            (who.to_owned(), target.to_owned(), action.to_owned(), Outcome::Done)
        };
        assert!(ours.contains(&entry("Ms Okonkwo", "LAB-07")), "console log: {action} in {ours:?}");
        assert!(
            theirs.iter().any(|(who, _, what, _)| who == "Ms Okonkwo" && what == action),
            "student log: {action} in {theirs:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_console_that_is_not_enrolled_gets_nothing() {
    let teacher = Teacher::start(None).await;
    let mut stranger = Teacher::start(None).await;
    let student = Student::start(1, vec![teacher.enrolment(Role::Teacher).into()]).await;

    let answer = stranger.handle.add_by_address(student.address()).await;
    assert!(matches!(answer, Err(AddError::NotEnrolled)), "{answer:?}");
    assert!(stranger.handle.settings().pcs.is_empty());
    assert!(!stranger.handle.is_online(&student.node.public_key()));
    assert!(stranger.events.try_recv().is_err(), "it isn't even told the PC's name");
    assert!(student.pc.watching().connected.is_empty());
    let look = Command::Look(LookCommand::StopWall);
    let answer = stranger.handle.request(&student.node.public_key(), look).await;
    assert_eq!(answer, Err(RequestError::Offline));
}

/// A slow PC may give up just when this side has finished greeting it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pc_that_hangs_up_is_not_called_a_stranger() {
    let teacher = Teacher::start(None).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let busy = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        drop(rw_link::accept(stream, &Identity::generate().unwrap()).await.unwrap());
    });
    let answer = teacher.handle.add_by_address(address).await;
    assert!(matches!(answer, Err(AddError::HungUp)), "{answer:?}");
    busy.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pc_with_a_made_up_token_is_refused() {
    let mut teacher = Teacher::start(None).await;
    let mut console: EnrolledConsole = teacher.enrolment(Role::Teacher).into();
    console.token = Some(Token::generate().unwrap());
    let student = Student::start(4, vec![console]).await;

    let answer = teacher.handle.add_by_address(student.address()).await;
    assert!(matches!(answer, Err(AddError::NotEnrolled)), "{answer:?}");
    let refused =
        |event: &ConsoleEvent| matches!(event, ConsoleEvent::Refused { name } if name == "LAB-04");
    teacher.wait_for("the refusal", refused).await;
    assert!(teacher.handle.settings().pcs.is_empty());
    assert!(student.settings().consoles[0].token.is_some(), "it may still be enrolled properly");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pc_behind_a_firewall_connects_to_the_console() {
    let mut teacher = Teacher::start(Some(SocketAddr::from(([127, 0, 0, 1], 0)))).await;
    let mut console: EnrolledConsole = teacher.enrolment(Role::Viewer).into();
    console.addresses = vec![teacher.handle.listening().unwrap().to_string()];
    let student = Student::start(5, vec![console]).await;

    let key = student.node.public_key();
    teacher.wait_for_link(key, LinkState::Online).await;
    let settings = teacher.handle.settings();
    assert_eq!(settings.pc(&key).unwrap().address, None, "we can't reach it ourselves");
    teacher.handle.set_wall(&key, Some(WALL));
    assert_eq!(teacher.next_picture(WALL.stream).await.0, key);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pictures_come_back_after_a_pc_restarts() {
    let mut teacher = Teacher::start(None).await;
    let folder = TempDir::new().unwrap();
    let console = teacher.enrolment(Role::Teacher).into();
    let settings = StudentSettings { consoles: vec![console], ..StudentSettings::default() };
    SettingsFile::new(folder.path().join("student.toml")).save(&settings).unwrap();
    let identity = Identity::generate().unwrap();
    let copy = || Identity::from_private((*identity.private_bytes()).into()).unwrap();

    let student = Student::resume(folder, 3, copy(), 0).await;
    let (key, port) = (student.node.public_key(), student.node.address().port());
    teacher.handle.add_by_address(student.address()).await.unwrap();
    teacher.wait_for_link(key, LinkState::Online).await;
    teacher.handle.set_wall(&key, Some(WALL));
    teacher.next_picture(WALL.stream).await;

    // The student PC restarts.
    let folder = student.folder;
    student.node.stop().await;
    drop(student.pc);
    teacher.wait_for_link(key, LinkState::Offline).await;
    while teacher.pictures.try_recv().is_ok() {}
    tokio::time::sleep(Duration::from_millis(300)).await;
    let student = Student::resume(folder, 3, copy(), port).await;
    teacher.wait_for_link(key, LinkState::Online).await;
    assert_eq!(teacher.next_picture(WALL.stream).await.0, key, "nobody had to ask again");
    student.sees("they are on the wall again", |w| w.on_wall == ["Ms Okonkwo"]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_console_finds_its_pcs_again_after_it_restarts() {
    let folder = TempDir::new().unwrap();
    let identity = Identity::generate().unwrap();
    let copy = || Identity::from_private((*identity.private_bytes()).into()).unwrap();
    let mut teacher = Teacher::resume(folder, copy(), None).await;
    let student = Student::start(8, vec![teacher.enrolment(Role::Teacher).into()]).await;
    let key = student.node.public_key();
    teacher.handle.add_by_address(student.address()).await.unwrap();
    teacher.wait_for_link(key, LinkState::Online).await;

    let Teacher { console, handle, folder, .. } = teacher;
    drop(handle);
    console.stop().await;
    student.sees("the console is gone", |w| w.connected.is_empty()).await;

    let mut teacher = Teacher::resume(folder, copy(), None).await;
    teacher.wait_for_link(key, LinkState::Online).await;
    student.sees("the console is back", |w| w.connected.len() == 1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn versions_that_cannot_work_together_say_so() {
    let mut teacher = Teacher::start(Some(SocketAddr::from(([127, 0, 0, 1], 0)))).await;
    let file = teacher.enrolment(Role::Teacher);
    let pc = Identity::generate().unwrap();

    // A PC from the future, enrolled properly.
    let stream = TcpStream::connect(teacher.handle.listening().unwrap()).await.unwrap();
    let secured = rw_link::connect(stream, &pc, Some(&file.console_key)).await.unwrap();
    let mut hello = Hello::new("LAB-99", Capabilities::default());
    (hello.min_protocol, hello.max_protocol) = (900, 901);
    hello.enrolment_proof = Some(file.token.prove(secured.binding(), &pc.public()));
    let (sender, mut receiver) = rw_link::start(secured, LinkOptions::default());
    sender.send(Channel::Control, encode(&ToConsole::Hello(hello)).unwrap()).await.unwrap();

    teacher.wait_for_link(pc.public(), LinkState::Incompatible).await;
    let (_, greeting) = timeout(PATIENCE, receiver.recv()).await.unwrap().unwrap();
    assert!(
        matches!(decode(&greeting), Ok(ToStudent::Hello(_))),
        "the PC learns our version, so it can explain the problem too"
    );
    assert!(!teacher.handle.is_online(&pc.public()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_forgotten_pc_needs_a_new_enrolment() {
    let mut teacher = Teacher::start(None).await;
    let student = Student::start(6, vec![teacher.enrolment(Role::Teacher).into()]).await;
    let key = student.node.public_key();
    teacher.handle.add_by_address(student.address()).await.unwrap();
    teacher.wait_for_link(key, LinkState::Online).await;
    eventually("the used token is deleted", || student.settings().consoles[0].token.is_none())
        .await;

    teacher.handle.forget(&key).unwrap();
    student.sees("the console is gone", |w| w.connected.is_empty()).await;
    assert!(teacher.handle.add_by_address(student.address()).await.is_err());
    teacher.wait_for("the refusal", |event| matches!(event, ConsoleEvent::Refused { .. })).await;
    assert!(teacher.handle.settings().pcs.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_last_wish_for_a_wall_picture_wins() {
    let mut teacher = Teacher::start(None).await;
    let student = Student::start(9, vec![teacher.enrolment(Role::Teacher).into()]).await;
    let key = student.node.public_key();
    teacher.handle.add_by_address(student.address()).await.unwrap();
    teacher.wait_for_link(key, LinkState::Online).await;

    // As when the teacher scrolls back and forth quickly.
    for _ in 0..20 {
        teacher.handle.set_wall(&key, Some(WALL));
        teacher.handle.set_wall(&key, None);
    }
    teacher.handle.set_wall(&key, Some(WALL));
    student.sees("they are on the wall", |w| !w.on_wall.is_empty()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!student.pc.watching().on_wall.is_empty(), "a late stop must not win");

    teacher.handle.set_wall(&key, None);
    student.sees("nobody is watching", |w| w.on_wall.is_empty()).await;
    let started = |logged: &rw_console::LoggedAction| logged.record.action == "look.wall.start";
    let all = teacher.handle.actions(jiff::Timestamp::MIN, jiff::Timestamp::MAX, 100).unwrap();
    assert_eq!(all.iter().filter(|logged| started(logged)).count(), 1, "scrolling isn't logged");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn listening_can_be_switched_on_and_off() {
    let mut teacher = Teacher::start(None).await;
    assert_eq!(teacher.handle.listening(), None);
    teacher.handle.listen_on(Some(SocketAddr::from(([127, 0, 0, 1], 0)))).unwrap();
    let address = teacher.handle.listening().unwrap();

    // A port someone else uses leaves the working one alone.
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut other = Teacher::start(Some(taken.local_addr().unwrap())).await;
    let failed = |event: &ConsoleEvent| matches!(event, ConsoleEvent::NotListening { .. });
    other.wait_for("the reason why it isn't listening", failed).await;
    assert!(teacher.handle.listen_on(Some(taken.local_addr().unwrap())).is_err());
    assert_eq!(teacher.handle.listening(), Some(address));

    let mut console: EnrolledConsole = teacher.enrolment(Role::Teacher).into();
    console.addresses = vec![address.to_string()];
    let student = Student::start(2, vec![console]).await;
    teacher.wait_for_link(student.node.public_key(), LinkState::Online).await;

    teacher.handle.listen_on(None).unwrap();
    assert_eq!(teacher.handle.listening(), None);
    eventually("the port is closed", || std::net::TcpStream::connect(address).is_err()).await;
}
