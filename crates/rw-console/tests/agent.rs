//! The student side split in two, as on a real PC: the network here, and the desk
//! behind a pair of pipes.

mod common;

use std::{net::SocketAddr, sync::Arc, time::Duration};

use common::{Teacher, eventually};
use rw_console::{
    CAMERA, CallEnd, CameraEnd, Collection, ConsoleEvent, HandOut, Hears, LinkState, OpenScreen,
    Pickup, RecordingFormat, RecordingSettings, RequestError, RulesOrder, Seat, ShareLook,
    ShareSource, Sorting, Sound, TransferState,
};
use rw_link::Identity;
use rw_media::{TestPattern, voice::Tone};
use rw_policy::{
    apps::{AppPattern, AppPolicy, ListMode},
    limits::{DailyLimit, LimitAction},
    password::HashedPassword,
    ruleset::{DeviceRules, RuleSet},
};
use rw_proto::{
    Blocked, Capabilities, Command, HelpCommand, Hold, Letter, LetterKind, LookCommand,
    MediaPayload, MessageId, MonitorChoice, Power, PowerAction, PublicKey, Refusal, Reply, Role,
    RunCommand, ScreenState, Shell, SiteDetail, StreamId, TerminalCommand, TerminalEvent,
    TerminalId, TerminalSize, UsageNote, UsageSettings, Used, WallOptions,
    files::{Afterwards, Folder, FoundFile, IfThere, Location, PART_SIZE},
};
use rw_store::SettingsFile;
use rw_student::{
    Deed, Kind, Node, NodeConfig, Password, SimulatedPc, StudentAction, StudentSettings,
    Switchboard, run_agent,
};
use tempfile::TempDir;
use tokio::{sync::oneshot, task::JoinHandle};

const WALL: WallOptions = WallOptions {
    stream: StreamId(1),
    monitor: MonitorChoice::Primary,
    interval_ms: 50,
    max_width: 320,
    max_height: 200,
    quality: 70,
};

struct Service {
    node: Node,
    board: Switchboard,
    /// The PC as a whole. Whoever is signed in has a desk of their own.
    machine: Arc<SimulatedPc>,
    _folder: TempDir,
}

/// Somebody signs in: an agent starts and is connected with pipes.
async fn sign_in(board: &Switchboard, seed: u32) -> (Desk, JoinHandle<()>) {
    let (near, far) = tokio::io::duplex(64 * 1024);
    let (from_agent, to_agent) = tokio::io::split(near);
    let (from_service, to_service) = tokio::io::split(far);
    let pc = Arc::new(SimulatedPc::new(seed));
    let (send_desk, desk) = oneshot::channel();
    let agent = tokio::spawn(run_agent(pc.clone(), from_service, to_service, |desk| {
        let _ = send_desk.send(desk);
    }));
    let board = board.clone();
    let served = tokio::spawn(async move { board.serve(from_agent, to_agent).await });
    (Desk { pc, desk: desk.await.unwrap(), agent }, served)
}

struct Desk {
    pc: Arc<SimulatedPc>,
    desk: rw_student::DeskHandle,
    agent: JoinHandle<std::io::Result<()>>,
}

async fn start() -> (Teacher, Service, PublicKey) {
    start_as(Role::Teacher).await
}

async fn start_as(role: Role) -> (Teacher, Service, PublicKey) {
    // This teacher has an even voice and no loudspeakers.
    let sound = Sound { microphone: Arc::new(|| Ok(Box::new(Tone::new(700)))), ..Sound::none() };
    let mut teacher = Teacher::start_with("Ms Okonkwo", None, sound).await;
    let folder = TempDir::new().unwrap();
    let mut file = teacher.enrolment(role);
    file.may_ask_for_camera = true;
    let settings = StudentSettings { consoles: vec![file.into()], ..StudentSettings::default() };
    SettingsFile::new(folder.path().join("student.toml")).save(&settings).unwrap();
    let config = NodeConfig {
        name: "LAB-01".into(),
        folder: folder.path().into(),
        listen: Some(SocketAddr::from(([127, 0, 0, 1], 0))),
        media: Capabilities::default(),
        dry_run: true,
        kind: Kind::Pc,
    };
    let (board, machine) = (Switchboard::start(), Arc::new(SimulatedPc::new(0)));
    let identity = Identity::generate().unwrap();
    let node = Node::start(config, identity, board.desk(), machine.clone()).await.unwrap();
    let key = node.public_key();
    teacher.handle.add_by_address(node.address().to_string()).await.unwrap();
    teacher.wait_for_link(key, LinkState::Online).await;
    (teacher, Service { node, board, machine, _folder: folder }, key)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wishes_made_before_anyone_signs_in_come_true_afterwards() {
    let (mut teacher, service, key) = start().await;
    teacher.wait_for("nobody is signed in", |event| {
        matches!(event, ConsoleEvent::Status { status, .. } if status.screen == ScreenState::NoUser)
    }).await;
    teacher.handle.set_wall(&key, Some(WALL));
    let hold = Hold { lock_input: true, eyes_up: None };
    teacher.handle.set_hold(&key, hold);
    let letter = |id, keep_open| Letter {
        id: MessageId(id),
        text: "Test in progress".into(),
        kind: LetterKind::Message { keep_open, lock_input: false },
    };
    teacher.handle.send_letter(&key, letter(1, true)).await.unwrap();
    let refused = teacher.handle.send_letter(&key, letter(2, false)).await;
    assert_eq!(refused, Err(RequestError::Refused(Refusal::NoUser)));
    let snapshot = Command::Look(LookCommand::Snapshot(MonitorChoice::Primary));
    let refused = teacher.handle.request(&key, snapshot.clone()).await;
    assert_eq!(refused, Err(RequestError::Refused(Refusal::NoUser)));

    let (student, served) = sign_in(&service.board, 1).await;
    let (_, packet) = teacher.next_picture(WALL.stream).await;
    assert!(matches!(packet.payload, MediaPayload::Picture(_)));
    eventually("the lock holds", || student.pc.is_locked()).await;
    assert_eq!(student.pc.scene().watching.on_wall, ["Ms Okonkwo"]);
    let has_message = |pc: &SimulatedPc| {
        let letters = pc.scene().letters;
        letters.len() == 1 && letters[0].letter.id == MessageId(1) && !letters[0].can_close
    };
    eventually("the message is there", || has_message(&student.pc)).await;
    let snapshot = teacher.handle.request(&key, snapshot).await;
    assert!(matches!(snapshot, Ok(Reply::Snapshot(_))));

    // Fast user switching: somebody else takes over, and the pictures go on.
    drop(student);
    let (next, _served) = sign_in(&service.board, 2).await;
    eventually("the lock holds for the next one", || next.pc.is_locked()).await;
    eventually("so does the message", || has_message(&next.pc)).await;
    served.await.unwrap();
    for _ in 0..5 {
        teacher.next_picture(WALL.stream).await;
    }
    drop(service.node);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_shared_screen_stays_when_users_switch_unless_one_closed_it() {
    let (teacher, service, key) = start().await;
    let open: OpenScreen = Arc::new(|| Ok(Box::new(TestPattern::new(9, 640, 360).paused())));
    let source = ShareSource::Own { open, monitor: MonitorChoice::Primary };
    let look = ShareLook { can_close: true, ..ShareLook::default() };
    teacher.handle.share(source, &[key], look).unwrap();

    let (student, _served) = sign_in(&service.board, 1).await;
    eventually("the picture is there", || student.pc.shared_picture().is_some()).await;
    drop(student);
    let (next, _served) = sign_in(&service.board, 2).await;
    eventually("the next one sees it as well", || next.pc.shared_picture().is_some()).await;

    next.desk.student(StudentAction::CloseShared);
    let closed = || {
        let seats = teacher.handle.sharing().map(|sharing| sharing.seats).unwrap_or_default();
        seats.get(&key) == Some(&Seat::Closed)
    };
    eventually("the teacher knows that it was closed", closed).await;
    drop(next);
    let (last, _served) = sign_in(&service.board, 3).await;
    let is_connected = || !last.pc.scene().watching.connected.is_empty();
    eventually("the last one is connected", is_connected).await;
    assert_eq!(last.pc.scene().shared, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_teacher_speaks_on_when_users_switch() {
    let (teacher, service, key) = start().await;
    teacher.handle.speak_to(&[key]).unwrap();
    let is_heard = |student: &Desk| student.pc.heard().is_some_and(|it| it.abs_diff(700) < 50);
    let hears = || teacher.handle.voice().unwrap().listeners[&key].clone();
    let (student, _served) = sign_in(&service.board, 1).await;
    eventually("the first one hears it", || is_heard(&student)).await;
    eventually("the teacher knows", || hears() == Hears::At(40)).await;
    let old = Arc::clone(&student.pc);
    drop(student);
    let (next, _served) = sign_in(&service.board, 2).await;
    next.pc.set_volume(70);
    eventually("so does the next", || is_heard(&next)).await;
    eventually("the teacher knows", || hears() == Hears::At(70)).await;
    eventually("the first one doesn't any more", || old.heard().is_none()).await;
    teacher.handle.stop_speaking();
    eventually("it is over", || next.pc.scene().voice.is_none() && next.pc.heard().is_none()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_belongs_to_whoever_took_it() {
    let (mut teacher, service, key) = start().await;
    let is_end = |event: &ConsoleEvent| matches!(event, ConsoleEvent::CallEnded { .. });
    teacher.handle.call(&key);
    let ended = teacher.wait_for("nobody to be there", is_end).await;
    assert!(matches!(ended, ConsoleEvent::CallEnded { why: CallEnd::Refused(_), .. }));

    let (student, _served) = sign_in(&service.board, 1).await;
    teacher.handle.call(&key);
    eventually("it rings", || student.pc.scene().voice.is_some()).await;
    student.desk.student(StudentAction::TakeCall);
    eventually("they talk", || student.pc.is_listened_to()).await;
    let old = Arc::clone(&student.pc);
    drop(student);
    let (next, _served) = sign_in(&service.board, 2).await;
    let ended = teacher.wait_for("the end", is_end).await;
    assert!(matches!(ended, ConsoleEvent::CallEnded { why: CallEnd::SignedOut, .. }));
    eventually("the microphone is off", || !old.is_listened_to()).await;
    let is_connected = || !next.pc.scene().watching.connected.is_empty();
    eventually("the next one is connected", is_connected).await;
    assert!(next.pc.scene().voice.is_none() && !next.pc.is_listened_to());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_camera_goes_off_with_whoever_switched_it_on() {
    let (mut teacher, service, key) = start().await;
    let ends = |wanted: CameraEnd| move |event: &ConsoleEvent| matches!(event, ConsoleEvent::CameraEnded { why, .. } if *why == wanted);
    teacher.handle.ask_for_cameras(&[key]);
    let nobody = CameraEnd::Refused(Refusal::NoUser.to_string());
    teacher.wait_for("nobody is there", ends(nobody)).await;

    let (student, _served) = sign_in(&service.board, 1).await;
    teacher.handle.ask_for_cameras(&[key]);
    eventually("they are asked", || student.pc.scene().camera.is_some()).await;
    student.desk.student(StudentAction::CameraOn);
    let (_, picture) = teacher.next_picture(CAMERA).await;
    assert!(matches!(picture.payload, MediaPayload::Picture(_)) && student.pc.is_seen());

    let (next, _served) = sign_in(&service.board, 2).await;
    teacher.wait_for("the end", ends(CameraEnd::SignedOut)).await;
    eventually("the camera is off", || !student.pc.is_seen()).await;
    assert!(next.pc.scene().camera.is_none() && !next.pc.is_seen());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_signed_out_student_is_noticed() {
    let (mut teacher, service, key) = start().await;
    let (student, served) = sign_in(&service.board, 1).await;
    teacher
        .wait_for(
            "somebody is signed in",
            |event| matches!(event, ConsoleEvent::Status { status, .. } if status.user.is_some()),
        )
        .await;
    student.desk.student(StudentAction::RaiseHand(true));
    teacher
        .wait_for("the hand", |event| matches!(event, ConsoleEvent::Hand { raised: true, .. }))
        .await;

    student.agent.abort();
    teacher.wait_for("nobody is signed in", |event| {
        matches!(event, ConsoleEvent::Status { status, .. } if status.screen == ScreenState::NoUser)
    }).await;
    served.await.unwrap();
    let ask = Command::Help(HelpCommand::GetClipboard);
    let refused = teacher.handle.request(&key, ask).await;
    assert_eq!(refused, Err(RequestError::Refused(Refusal::NoUser)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_agent_without_its_service_lets_go_of_everything() {
    let (teacher, service, key) = start().await;
    let (student, served) = sign_in(&service.board, 1).await;
    teacher.handle.set_hold(&key, Hold { lock_input: true, eyes_up: Some(String::new()) });
    eventually("the lock holds", || student.pc.is_locked()).await;

    // The service stops without warning.
    let Service { node, board, .. } = service;
    let pc = Arc::clone(&student.pc);
    node.stop().await;
    served.abort();
    drop(board);
    eventually("the keyboard works again", || !pc.is_locked()).await;
    eventually("nothing covers the screen", || pc.scene().eyes_up.is_none()).await;
}

fn after(seconds: u16, action: PowerAction) -> Command {
    Command::Run(RunCommand::Power(Power { action, seconds, force: false }))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pc_is_switched_off_with_or_without_a_user() {
    let (teacher, service, key) = start().await;
    // Nobody is there who could be signed out.
    for action in [PowerAction::SignOut, PowerAction::Lock] {
        let refused = teacher.handle.request(&key, after(0, action)).await;
        assert_eq!(refused, Err(RequestError::Refused(Refusal::NoUser)));
    }
    teacher.handle.request(&key, after(2, PowerAction::ShutDown)).await.unwrap();
    // Whoever signs in meanwhile sees what is coming.
    let (student, _served) = sign_in(&service.board, 1).await;
    eventually("the countdown shows", || student.pc.scene().leaving.is_some()).await;
    drop(student);
    let went = || service.machine.went() == [(PowerAction::ShutDown, false)];
    eventually("the PC is switched off", went).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_else_is_signed_out() {
    let (teacher, service, key) = start().await;
    let (student, _served) = sign_in(&service.board, 1).await;
    eventually("the first one is connected", || !student.pc.scene().watching.connected.is_empty())
        .await;
    teacher.handle.request(&key, after(2, PowerAction::SignOut)).await.unwrap();
    eventually("the countdown shows", || student.pc.scene().leaving.is_some()).await;
    // Somebody else takes over just before it ends.
    drop(student);
    let (next, _served) = sign_in(&service.board, 2).await;
    eventually("the countdown is over", || next.pc.has_shown(|scene| scene.leaving.is_some()))
        .await;
    eventually("the notice is gone", || next.pc.scene().leaving.is_none()).await;
    assert!(next.pc.went().is_empty() && service.machine.went().is_empty());

    teacher.handle.request(&key, after(1, PowerAction::SignOut)).await.unwrap();
    let went = || next.pc.went() == [(PowerAction::SignOut, false)];
    eventually("this one was meant", went).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_limited_sound_stays_so_when_users_switch() {
    let (teacher, service, key) = start().await;
    teacher.handle.set_loudest(&key, Some(20));
    for seed in [1, 2] {
        let (student, _served) = sign_in(&service.board, seed).await;
        eventually("the sound is limited", || student.pc.loudest() == Some(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rules_apply_to_whoever_signs_in() {
    let (mut teacher, service, key) = start().await;
    let set = RuleSet {
        id: 7,
        name: "An hour".into(),
        apps: AppPolicy {
            mode: ListMode::BlockListed,
            patterns: vec![AppPattern::parse("starhopper").unwrap()],
        },
        devices: DeviceRules { block_printing: true, ..DeviceRules::default() },
        limit: Some(DailyLimit {
            minutes: 60,
            countdown_secs: 60,
            warning: None,
            action: LimitAction::SignOut,
            include_admins: true,
        }),
        ..RuleSet::default()
    };
    let written = teacher.handle.change_settings(|settings| {
        settings.rules.sets.push(set);
        settings.rules.password = Some(HashedPassword::new("open sesame", [1; 16]).unwrap());
    });
    written.unwrap();
    // Nobody has to be there for it.
    let order = RulesOrder::Use { set: 7, until: None };
    teacher.handle.order_rules(&key, order).await.unwrap();
    eventually("Windows follows", || service.machine.enforced().devices.block_printing).await;

    let (student, _served) = sign_in(&service.board, 1).await;
    let name = |desk: &Desk| desk.pc.scene().rules.map(|rules| rules.name);
    let minutes = |desk: &Desk| desk.pc.scene().time.map(|time| time.minutes);
    eventually("they see the rules", || name(&student).as_deref() == Some("An hour")).await;
    eventually("and how long they have", || minutes(&student) == Some(60)).await;
    let password = Password("open sesame".into());
    student.desk.student(StudentAction::MoreTime { password, minutes: 10 });
    eventually("there is more time", || minutes(&student) == Some(70)).await;
    // What is open at the first look counts as open before the rules came.
    let has_looked = || {
        let news = student.pc.news();
        news.iter().any(|news| matches!(news.deed, Deed::StoppingProgram { .. }))
    };
    eventually("somebody has looked", has_looked).await;
    student.pc.open_program("Star Hopper", "starhopper.exe");
    let is_hopper = |event: &ConsoleEvent| {
        let hopper = Blocked::Program("Star Hopper".into());
        matches!(event, ConsoleEvent::Blocked { pc, what } if *pc == key && *what == hopper)
    };
    teacher.wait_for("the program", is_hopper).await;

    drop(student);
    let (next, _served) = sign_in(&service.board, 2).await;
    eventually("the next one sees the rules", || name(&next).is_some()).await;
    eventually("with a time of their own", || minutes(&next) == Some(60)).await;
}

fn documents() -> Location {
    Location { folder: Folder::Documents, below: String::new() }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whoever_signs_in_meanwhile_gets_every_file() {
    let (teacher, service, key) = start().await;
    let (student, _served) = sign_in(&service.board, 1).await;
    let home = TempDir::new().unwrap();
    let project = home.path().join("Project");
    std::fs::create_dir(&project).unwrap();
    for number in 0..4 {
        std::fs::write(project.join(format!("{number}.bin")), vec![number; PART_SIZE]).unwrap();
    }
    teacher.handle.set_speed_limit(Some(2 * PART_SIZE as u64));
    let (items, to) = (vec![project], documents());
    let wanted = HandOut { items, to, if_there: IfThere::KeepBoth, then: Afterwards::Nothing };
    teacher.handle.hand_out(wanted, &[key]);
    let progress = || teacher.handle.transfers()[0].pcs[0].clone();
    eventually("the first files are there", || progress().files >= 1).await;
    let first = Location { below: "Project".into(), ..documents() };
    let there = student.pc.files().list(&first).len();
    assert!((1..4).contains(&there), "{there}");
    drop(student);

    let (next, _served) = sign_in(&service.board, 2).await;
    teacher.handle.set_speed_limit(None);
    eventually("it is over", || progress().state.is_over()).await;
    let done = progress();
    assert_eq!((done.state, done.files, done.of_files), (TransferState::Done, 4, 4));
    assert_eq!(next.pc.files().list(&first), ["0.bin", "1.bin", "2.bin", "3.bin"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_elses_files_are_collected_or_deleted() {
    let (mut teacher, service, key) = start().await;
    let (student, _served) = sign_in(&service.board, 1).await;
    student.pc.files().put(&documents(), "Homework.docx", "by the first").unwrap();
    let is_user = |name: &'static str| {
        move |event: &ConsoleEvent| {
            matches!(event, ConsoleEvent::Status { status, .. }
                if status.user.as_deref() == Some(name))
        }
    };
    teacher.wait_for("the first one", is_user("student1")).await;
    let mut files = Vec::new();
    let found = |some: Vec<FoundFile>| files.extend(some);
    let end = teacher.handle.find_files(&key, documents(), vec![], true, found).await.unwrap();
    assert_eq!((files.len(), end.user.as_str()), (1, "student1"));
    drop(student);

    let (next, _served) = sign_in(&service.board, 2).await;
    next.pc.files().put(&documents(), "Homework.docx", "by the second").unwrap();
    teacher.wait_for("the second one", is_user("student2")).await;
    let home = TempDir::new().unwrap();
    let paths = [files[0].path.clone()];
    let pickup = Pickup { pc: key, label: "The first".into(), user: end.user.clone(), files };
    let (from, into, sorting) = (documents(), home.path().to_owned(), Sorting::Folders);
    teacher.handle.collect(Collection { from, pickups: vec![pickup], into, sorting });
    let state = || teacher.handle.transfers()[0].pcs[0].state.clone();
    eventually("it is over", || state().is_over()).await;
    let reason = "someone else is signed in there now".to_owned();
    assert_eq!(state(), TransferState::Failed(reason.clone()));
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
    let refused = teacher.handle.delete_files(&key, &end.user, documents(), &paths).await;
    assert_eq!(refused, Err(RequestError::Refused(Refusal::Failed(reason))));
    assert_eq!(next.pc.files().list(&documents()), ["Homework.docx"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_command_line_ends_with_the_user_it_belongs_to() {
    let (mut teacher, service, key) = start_as(Role::Admin).await;
    let id = TerminalId(3);
    let (shell, size) = (Shell::CommandPrompt, TerminalSize::new(80, 25));
    let open = || Command::Terminal(TerminalCommand::Open { id, shell, size });
    let refused = teacher.handle.request(&key, open()).await;
    assert_eq!(refused, Err(RequestError::Refused(Refusal::NoUser)));

    let (student, _served) = sign_in(&service.board, 1).await;
    teacher.handle.request(&key, open()).await.unwrap();
    assert_eq!(student.pc.open_shells(), 1);
    let old = student.pc.clone();
    drop(student);
    let (next, _served) = sign_in(&service.board, 2).await;
    let is_end = |event: &ConsoleEvent| {
        let ended = TerminalEvent::Ended(id);
        matches!(event, ConsoleEvent::Terminal { event, .. } if *event == ended)
    };
    teacher.wait_for("the end", is_end).await;
    eventually("it is closed", || old.open_shells() == 0).await;
    assert_eq!(next.pc.open_shells(), 0);
    // The next one is theirs.
    teacher.handle.request(&key, open()).await.unwrap();
    assert_eq!(next.pc.open_shells(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobodys_recording_goes_on_with_somebody_else() {
    let (teacher, service, key) = start().await;
    let settings = RecordingSettings {
        format: RecordingFormat::Pictures,
        interval_ms: 100,
        ..RecordingSettings::default()
    };
    teacher.handle.set_recording(settings).unwrap();
    teacher.handle.record(&[key], true);
    let now = teacher.handle.recording_now()[&key].clone();
    assert!(
        now.by_hand && now.since.is_none() && now.problem.is_none(),
        "nobody is there: {now:?}"
    );

    let recordings = || teacher.handle.recordings().unwrap();
    let (student, _served) = sign_in(&service.board, 1).await;
    eventually("the first one is recorded", || recordings().len() == 1).await;
    eventually("and told", || student.pc.watching().recording == ["Ms Okonkwo"]).await;
    drop(student);
    let (next, _served) = sign_in(&service.board, 2).await;
    eventually("so is the second", || recordings().len() == 2).await;
    eventually("and told as well", || next.pc.watching().recording == ["Ms Okonkwo"]).await;
    let users: Vec<_> = recordings().into_iter().filter_map(|it| it.entry.user).collect();
    assert_eq!(users, ["student2", "student1"]);
    eventually("the first one is complete", || recordings()[1].entry.length.is_some()).await;
}

/// Reads the PC's notes until there is one of this student with this program.
async fn noted(teacher: &Teacher, service: &Service, user: &str, wanted: &str) -> Vec<UsageNote> {
    for _ in 0..200 {
        // Whatever is younger than a minute isn't worth a note yet.
        service.machine.let_pass(Duration::from_secs(61));
        teacher.handle.collect_usage();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut notes = Vec::new();
        teacher.handle.read_usage(0..i64::MAX, |collected| notes.push(collected.note)).unwrap();
        let is_it = |used: &Used| matches!(used, Used::Program { file, .. } if file == wanted);
        if notes.iter().any(|note| note.user == user && is_it(&note.used)) {
            return notes;
        }
    }
    panic!("gave up waiting for {wanted} of {user}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_student_is_told_about_notes_and_has_their_own() {
    let (teacher, service, _) = start_as(Role::Admin).await;
    let settings =
        UsageSettings { programs: true, sites: SiteDetail::Names, processes: false, keep_days: 30 };
    teacher.handle.set_usage(settings, 90).unwrap();
    let is_saved = || teacher.handle.settings().reports.waiting.is_empty();
    eventually("the PC knows, although nobody is there", is_saved).await;

    let (student, served) = sign_in(&service.board, 1).await;
    eventually("the first one is told", || student.pc.scene().notes.is_some()).await;
    student.pc.open_page("https://atlas.example/rivers", "Rivers");
    noted(&teacher, &service, "student1", "browser.exe").await;
    student.pc.make_private(true);
    student.pc.open_page("https://secret.example/", "Secret");
    student.pc.open_program("Star Hopper", "starhopper.exe");
    noted(&teacher, &service, "student1", "starhopper.exe").await;
    student.agent.abort();
    served.await.unwrap();

    let (next, _served) = sign_in(&service.board, 2).await;
    eventually("the second one is told", || next.pc.scene().notes.is_some()).await;
    next.pc.open_program("Atlas", "atlas.exe");
    let notes = noted(&teacher, &service, "student2", "atlas.exe").await;
    let sites: Vec<_> = notes
        .iter()
        .filter_map(|note| match &note.used {
            Used::Site { site, .. } => Some((note.user.as_str(), site.as_str())),
            _ => None,
        })
        .collect();
    assert!(!sites.is_empty() && sites.iter().all(|it| *it == ("student1", "atlas.example")));
    let is_game =
        |used: &Used| matches!(used, Used::Program { file, .. } if file == "starhopper.exe");
    assert!(notes.iter().all(|note| note.user == "student1" || !is_game(&note.used)));
}
