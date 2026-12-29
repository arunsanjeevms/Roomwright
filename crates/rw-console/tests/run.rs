//! Power, programs and sound, from the console to the student PC and back.

mod common;

use std::time::Duration;

use common::{Student, Teacher, connected, eventually};
use jiff::Timestamp;
use rw_console::{ConsoleEvent, LinkState, RequestError};
use rw_proto::{
    Command, HardwareAddress, Launch, LookCommand, Power, PowerAction, PowerState, PublicKey,
    Refusal, Reply, Role, RunCommand,
};
use rw_store::Outcome;
use rw_student::{Deed, News};
use tokio::net::UdpSocket;

fn after(seconds: u16, action: PowerAction) -> Command {
    Command::Run(RunCommand::Power(Power { action, seconds, force: false }))
}

fn is_power(key: PublicKey, check: impl Fn(&PowerState) -> bool) -> impl Fn(&ConsoleEvent) -> bool {
    move |event| matches!(event, ConsoleEvent::Power { pc, state } if *pc == key && check(state))
}

fn is_leaving(state: &PowerState) -> bool {
    matches!(state, PowerState::Leaving { .. })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_countdown_is_seen_on_both_sides_and_can_be_called_off() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    teacher.handle.request(&key, after(60, PowerAction::ShutDown)).await.unwrap();
    let leaving = student.pc.scene().leaving.expect("the student sees it");
    assert_eq!((leaving.from.as_str(), leaving.action), ("Ms Okonkwo", PowerAction::ShutDown));
    let left = leaving.at.duration_since(Timestamp::now()).as_secs();
    assert!((50..=60).contains(&left), "{left}");
    let event = teacher.wait_for("the countdown", is_power(key, is_leaving)).await;
    let ConsoleEvent::Power { state: PowerState::Leaving { action, seconds }, .. } = event else {
        unreachable!();
    };
    assert_eq!(action, PowerAction::ShutDown);
    assert!((50..=60).contains(&seconds), "{seconds}");

    // Another one takes its place, and after a dropout the console learns of it.
    teacher.handle.request(&key, after(40, PowerAction::Restart)).await.unwrap();
    assert_eq!(student.pc.scene().leaving.unwrap().action, PowerAction::Restart);
    teacher.reconnect(key).await;
    teacher.wait_for("the countdown again", is_power(key, is_leaving)).await;

    teacher.handle.request(&key, Command::Run(RunCommand::StayOn)).await.unwrap();
    assert_eq!(student.pc.scene().leaving, None);
    let stays = |state: &PowerState| *state == PowerState::Staying;
    teacher.wait_for("the PC stays on", is_power(key, stays)).await;
    assert!(student.pc.went().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_countdown_ends_even_if_the_teacher_has_gone() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    let mut command = after(1, PowerAction::ShutDown);
    if let Command::Run(RunCommand::Power(power)) = &mut command {
        power.force = true;
    }
    teacher.handle.request(&key, command).await.unwrap();
    drop(teacher);
    assert!(student.pc.went().is_empty() && student.pc.scene().leaving.is_some());
    eventually("the PC is switched off", || !student.pc.went().is_empty()).await;
    assert_eq!(student.pc.went(), [(PowerAction::ShutDown, true)]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sleeping_and_locking_need_no_countdown() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    for action in [PowerAction::Sleep, PowerAction::Lock, PowerAction::SignOut] {
        // The answer comes first, or a sleeping PC could never give it.
        teacher.handle.request(&key, after(0, action)).await.unwrap();
        assert_eq!(student.pc.scene().leaving, None);
        let went = || student.pc.went().last() == Some(&(action, false));
        eventually("it is done", went).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_teacher_hears_why_a_pc_is_still_on() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    // What this PC can never do is refused at once.
    let refused = teacher.handle.request(&key, after(30, PowerAction::Hibernate)).await;
    let reason = "this PC can't hibernate".to_owned();
    assert_eq!(refused, Err(RequestError::Refused(Refusal::Failed(reason))));
    let too_long = after(u16::MAX, PowerAction::ShutDown);
    let refused = teacher.handle.request(&key, too_long).await;
    assert_eq!(refused, Err(RequestError::Refused(Refusal::Unsupported)));
    assert_eq!(student.pc.scene().leaving, None);

    student.pc.break_down(Some("another user is signed in"));
    teacher.handle.request(&key, after(1, PowerAction::Restart)).await.unwrap();
    let is_stuck = |state: &PowerState| matches!(state, PowerState::Stuck { .. });
    let event = teacher.wait_for("the reason", is_power(key, is_stuck)).await;
    let reason = "another user is signed in".to_owned();
    let state = PowerState::Stuck { action: PowerAction::Restart, reason: reason.clone() };
    assert_eq!(event, ConsoleEvent::Power { pc: key, state });
    eventually("the notice is gone", || student.pc.scene().leaving.is_none()).await;

    // The student PC keeps that in its log as well.
    let Student { node, folder, .. } = student;
    node.stop().await;
    let log = rw_store::ActionLog::open(folder.path().join("actions.redb")).unwrap();
    let last = log.between(Timestamp::MIN, Timestamp::MAX, 1).unwrap().remove(0).record;
    assert_eq!((last.action.as_str(), last.actor.as_str()), ("run.restart", "Ms Okonkwo"));
    assert_eq!(last.outcome, Outcome::Refused(reason));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn programs_are_listed_and_closed_and_the_student_is_told() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    let run = |command| teacher.handle.request(&key, Command::Run(command));
    let close = |file: &str, force| run(RunCommand::Close { file: file.into(), force });
    let list = async || match run(RunCommand::Programs).await.unwrap() {
        Reply::Programs(programs) => programs,
        other => panic!("{other:?}"),
    };
    let programs = list().await;
    let game = programs.iter().find(|program| program.file == "starhopper.exe").unwrap();
    assert_eq!((game.name.as_str(), game.windows.len()), ("Star Hopper", 1));

    let closed = close("starhopper.exe", false).await.unwrap();
    assert_eq!(closed, Reply::Closed { name: "Star Hopper".into(), left: 0 });
    // This one asks the student whether to save, until it is forced.
    let closed = close("writer.exe", false).await.unwrap();
    assert_eq!(closed, Reply::Closed { name: "Writer".into(), left: 1 });
    assert_eq!(list().await.len(), programs.len() - 1);
    close("writer.exe", true).await.unwrap();
    assert_eq!(list().await.len(), programs.len() - 2);
    assert!(matches!(close("explorer.exe", true).await, Err(RequestError::Refused(_))));

    let launch = Launch { what: "https://example.org/".into(), arguments: String::new() };
    run(RunCommand::Open(launch.clone())).await.unwrap();
    assert_eq!(student.pc.ran().last(), Some(&RunCommand::Open(launch.clone())));
    let deeds: Vec<Deed> = student.pc.news().into_iter().map(|news| news.deed).collect();
    let expected = [
        Deed::Closed("Star Hopper".into()),
        Deed::Closing("Writer".into()),
        Deed::Closed("Writer".into()),
        Deed::Opened(launch.what),
    ];
    assert_eq!(deeds, expected);
    assert!(student.pc.news().iter().all(|News { from, .. }| from == "Ms Okonkwo"));

    // Looking at the list again and again is one action, but closing never is.
    let log = teacher.handle.actions(Timestamp::MIN, Timestamp::MAX, 20).unwrap();
    let kept: Vec<_> = log.iter().map(|entry| entry.record.action.as_str()).collect();
    assert_eq!(kept.iter().filter(|action| **action == "run.programs").count(), 1);
    assert_eq!(kept.iter().filter(|action| action.starts_with("run.close")).count(), 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_limited_sound_is_free_again_without_the_teacher() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    teacher.handle.set_loudest(&key, Some(30));
    eventually("the sound is limited", || student.pc.loudest() == Some(30)).await;
    let limit = student.pc.scene().sound.unwrap();
    assert_eq!((limit.from.as_str(), limit.loudest), ("Ms Okonkwo", 30));
    student.pc.forget_shown();
    teacher.handle.reconnect();
    let was_free = || student.pc.has_shown(|scene| scene.sound.is_none());
    eventually("it is free meanwhile", was_free).await;
    eventually("it is limited again", || student.pc.loudest() == Some(30)).await;

    teacher.handle.set_loudest(&key, None);
    eventually("it is free", || student.pc.loudest().is_none()).await;
    teacher.handle.set_loudest(&key, Some(0));
    eventually("it is silent", || student.pc.loudest() == Some(0)).await;
    drop(teacher);
    eventually("nobody keeps it silent", || student.pc.loudest().is_none()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whoever_may_only_look_changes_nothing() {
    let (teacher, student, key) = connected(Role::Viewer).await;
    // Until its first answer, a PC may be asked twice for what is kept in place.
    teacher.handle.request(&key, Command::Look(LookCommand::StopWall)).await.unwrap();
    for command in [
        after(0, PowerAction::ShutDown),
        Command::Run(RunCommand::StayOn),
        Command::Run(RunCommand::Programs),
        Command::Run(RunCommand::ShowDesktop),
    ] {
        let refused = teacher.handle.request(&key, command).await;
        assert_eq!(refused, Err(RequestError::Refused(Refusal::NeedsRole(Role::Teacher))));
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(student.pc.went().is_empty() && student.pc.ran().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pc_that_is_off_can_be_woken_by_its_card() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    let address = student.node.address();
    assert_eq!(teacher.handle.settings().pcs[0].cards, [HardwareAddress([2, 0, 0, 0, 0, 1])]);
    student.node.stop().await;
    teacher.wait_for_link(key, LinkState::Offline).await;

    // Its network card is still awake.
    let card = UdpSocket::bind(address).await.unwrap();
    assert_eq!(teacher.handle.wake(&[key], &[]).await, []);
    let mut heard = [0; 200];
    let length = tokio::time::timeout(common::PATIENCE, card.recv(&mut heard)).await;
    assert_eq!(length.unwrap().unwrap(), 102);
    assert!(heard[..102].ends_with(&[2, 0, 0, 0, 0, 1]));

    let unknown = {
        let settings = teacher.handle.change_settings(|settings| {
            settings.pcs[0].cards.clear();
            settings.pcs[0].key
        });
        settings.unwrap()
    };
    let failed = teacher.handle.wake(&[unknown], &[]).await;
    assert_eq!(failed.len(), 1);
    assert!(failed[0].1.contains("connected once"));
    let log = teacher.handle.actions(Timestamp::MIN, Timestamp::MAX, 2).unwrap();
    assert!(log.iter().all(|entry| entry.record.action == "run.wake"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pc_that_is_still_shutting_down_is_called_again_until_it_is_back() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    let address = student.node.address();
    let off = student.switch_off().await;
    teacher.wait_for_link(key, LinkState::Offline).await;
    assert_eq!(teacher.handle.wake(&[key], &[]).await, []);

    // Only now its network card is ready to hear anything.
    let card = UdpSocket::bind(address).await.unwrap();
    let mut heard = [0; 200];
    let length = tokio::time::timeout(common::PATIENCE, card.recv(&mut heard)).await;
    assert_eq!(length.unwrap().unwrap(), 102);
    drop(card);
    let student = off.switch_on().await;
    teacher.reconnect(key).await;

    // Whoever switches it off now wants it to stay off.
    student.switch_off().await;
    let card = UdpSocket::bind(address).await.unwrap();
    let silence = Duration::from_secs(9);
    assert!(tokio::time::timeout(silence, card.recv(&mut heard)).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_teacher_sees_a_countdown_and_may_call_it_off() {
    let mut first = Teacher::start_as("Ms Okonkwo", None).await;
    let mut second = Teacher::start_as("Mr Lind", None).await;
    let consoles =
        [&first, &second].map(|teacher| teacher.enrolment(Role::Teacher).into()).to_vec();
    let student = Student::start(1, consoles).await;
    let key = student.node.public_key();
    for teacher in [&mut first, &mut second] {
        teacher.handle.add_by_address(student.address()).await.unwrap();
        teacher.wait_for_link(key, LinkState::Online).await;
    }
    first.handle.request(&key, after(30, PowerAction::SignOut)).await.unwrap();
    second.wait_for("the countdown", is_power(key, is_leaving)).await;
    second.handle.request(&key, Command::Run(RunCommand::StayOn)).await.unwrap();
    let stays = |state: &PowerState| *state == PowerState::Staying;
    first.wait_for("the PC stays on", is_power(key, stays)).await;
    assert_eq!(student.pc.scene().leaving, None);
}
