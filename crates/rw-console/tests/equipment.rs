//! What hardware belongs to a PC, and who hears of it when some of it is gone.

mod common;

use std::time::Duration;

use common::{Student, Teacher, connected};
use rw_console::{ConsoleEvent, KnownEquipment, LinkState};
use rw_proto::{
    Command, EquipmentCommand, Part, PartEvent, PartKind, PublicKey, Refusal, Reply, Role, Standing,
};

async fn wait_for_state(
    teacher: &mut Teacher,
    pc: PublicKey,
    what: &str,
    check: impl Fn(&KnownEquipment) -> bool,
) -> KnownEquipment {
    let handle = teacher.handle.clone();
    let is_it = |event: &ConsoleEvent| {
        matches!(event, ConsoleEvent::Equipment { pc: from, .. } if *from == pc)
            && handle.equipment(&pc).is_some_and(|known| check(&known))
    };
    teacher.wait_for(what, is_it).await;
    teacher.handle.equipment(&pc).unwrap()
}

async fn ask(
    teacher: &Teacher,
    pc: &PublicKey,
    command: EquipmentCommand,
) -> Result<Reply, String> {
    let answer = teacher.handle.request(pc, Command::Equipment(command)).await;
    answer.map_err(|error| error.to_string())
}

fn in_slot_b(part: &Part) -> bool {
    part.place.as_deref() == Some("DIMM B1")
}

fn is_mouse(part: &Part) -> bool {
    part.kind == PartKind::Mouse
}

/// The PC looks twice, some time apart, so it is sure.
async fn look_twice(teacher: &Teacher, student: &Student, pc: &PublicKey) {
    for _ in 0..2 {
        ask(teacher, pc, EquipmentCommand::Look).await.unwrap();
        student.pc.let_pass(Duration::from_secs(5 * 60));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn memory_that_is_taken_overnight_is_missed_in_the_morning() {
    let (mut teacher, student, pc) = connected(Role::Teacher).await;
    let known =
        wait_for_state(&mut teacher, pc, "the list", |known| known.state.since.is_some()).await;
    assert!(known.state.parts.len() >= 7 && known.state.missing().next().is_none());
    assert!(known.state.parts.iter().all(|listed| listed.standing == Standing::Here));

    let off = student.switch_off().await;
    teacher.wait_for_link(pc, LinkState::Offline).await;
    let student = off.switch_on_without(in_slot_b).await;
    let handle = teacher.handle.clone();
    let news = |event: &ConsoleEvent| matches!(event, ConsoleEvent::Equipment { lost, .. } if !lost.is_empty());
    let ConsoleEvent::Equipment { lost, .. } = teacher.wait_for("the loss", news).await else {
        unreachable!()
    };
    let [(part, loss)] = lost.as_slice() else { panic!("{lost:?}") };
    assert!(in_slot_b(part) && part.serial.is_some() && part.size == Some(8 << 30));
    assert!(loss.last_seen < loss.noticed);
    assert_eq!(loss.last_user.as_ref().unwrap().name, "student1");

    // Nobody hears of it as news a second time, but everybody can look it up, also when
    // the PC itself has gone.
    drop(handle);
    student.switch_off().await;
    teacher.wait_for_link(pc, LinkState::Offline).await;
    let Teacher { console, handle, events, folder, .. } = teacher;
    let private = rw_link::Identity::generate().unwrap();
    drop((handle, events));
    console.stop().await;
    let teacher = Teacher::resume(folder, private, None).await;
    let known = teacher.handle.equipment(&pc).unwrap();
    assert_eq!(known.state.missing().map(|(part, _)| part).collect::<Vec<_>>(), [part]);
    assert!(known.heard >= loss.noticed);
    teacher.handle.forget(&pc).unwrap();
    assert_eq!(teacher.handle.equipment(&pc), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_teacher_decides_what_belongs_to_a_pc() {
    let (mut teacher, student, pc) = connected(Role::Teacher).await;
    wait_for_state(&mut teacher, pc, "the list", |known| known.state.since.is_some()).await;
    student.pc.let_pass(Duration::from_secs(60 * 60));
    ask(&teacher, &pc, EquipmentCommand::Look).await.unwrap();
    let mouse = student.pc.take_away(is_mouse).remove(0);
    look_twice(&teacher, &student, &pc).await;
    let missing = |known: &KnownEquipment| known.state.missing().next().is_some();
    let known = wait_for_state(&mut teacher, pc, "the loss", missing).await;
    assert_eq!(known.state.missing().next().unwrap().0, &mouse);

    // Another one comes in its place.
    let other = Part { id: "usb:Tapwell M20".into(), name: "Tapwell M20".into(), ..mouse.clone() };
    student.pc.plug_in(other.clone());
    ask(&teacher, &pc, EquipmentCommand::Add(vec![other.clone()])).await.unwrap();
    ask(&teacher, &pc, EquipmentCommand::Remove(vec![mouse.clone()])).await.unwrap();
    let is_settled = |known: &KnownEquipment| {
        known.state.parts.iter().all(|listed| listed.standing == Standing::Here)
    };
    let known = wait_for_state(&mut teacher, pc, "the new list", is_settled).await;
    let mice: Vec<_> = known.state.parts.iter().filter(|it| is_mouse(&it.part)).collect();
    assert_eq!((mice.len(), &mice[0].part), (1, &other));
    // What happened stays on record, with the name of whoever decided.
    let by = "Ms Okonkwo".to_owned();
    let events: Vec<_> = known.state.changes.iter().map(|change| &change.event).collect();
    let [PartEvent::Lost(_), PartEvent::Appeared, added, removed] = events.as_slice() else {
        panic!("{events:?}")
    };
    assert_eq!(**added, PartEvent::Added { by: by.clone() });
    assert_eq!(**removed, PartEvent::Removed { by });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whoever_may_only_look_changes_nothing() {
    let (mut teacher, _student, pc) = connected(Role::Viewer).await;
    wait_for_state(&mut teacher, pc, "the list", |known| known.state.since.is_some()).await;
    let error = ask(&teacher, &pc, EquipmentCommand::AsItIs).await.unwrap_err();
    assert_eq!(error, Refusal::NeedsRole(Role::Teacher).to_string());
}
