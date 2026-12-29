//! What a PC says about itself, and to whom.

mod common;

use common::{Student, Teacher, connected, eventually};
use rw_proto::{Command, Part, PublicKey, Reply, Role, SystemReport};
use rw_student::Deed;

async fn ask(teacher: &Teacher, pc: &PublicKey) -> Result<SystemReport, String> {
    match teacher.handle.request(pc, Command::System).await {
        Ok(Reply::System(report)) => Ok(*report),
        Ok(other) => panic!("{other:?}"),
        Err(error) => Err(error.to_string()),
    }
}

async fn is_told(student: &Student, and_people: bool) {
    let deed = Deed::LookedUpPc { and_people };
    let told = || student.pc.news().iter().any(|news| news.deed == deed);
    eventually("the student's note", told).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_administrator_sees_the_whole_pc() {
    let (teacher, student, pc) = connected(Role::Admin).await;
    let report = ask(&teacher, &pc).await.unwrap();
    assert_eq!(report.computer.model, "Fenwick Study 40");
    assert_eq!(report.computer.memory, 16 << 30);
    assert!(report.volumes[0].free < report.volumes[0].size);
    assert!(report.programs.iter().any(|program| program.name == "Writer"));
    let people = report.people.unwrap();
    assert!(people.accounts.iter().any(|account| account.name == "student1"));
    assert!(!people.wireless.is_empty() && !people.neighbours.is_empty());
    is_told(&student, true).await;

    // Both sides remember that somebody looked.
    let actions = teacher.handle.actions(jiff::Timestamp::MIN, jiff::Timestamp::MAX, 20).unwrap();
    assert!(actions.iter().any(|action| action.record.action == "system.report"));

    // It is looked up anew each time.
    student.pc.take_away(|part: &Part| part.place.as_deref() == Some("DIMM B1"));
    assert_eq!(ask(&teacher, &pc).await.unwrap().computer.memory, 8 << 30);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_else_sees_who_uses_a_pc() {
    let (teacher, student, pc) = connected(Role::Teacher).await;
    let report = ask(&teacher, &pc).await.unwrap();
    assert!(!report.programs.is_empty());
    assert_eq!(report.people, None);
    is_told(&student, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whoever_only_looks_is_refused() {
    let (teacher, student, pc) = connected(Role::Viewer).await;
    let refusal = ask(&teacher, &pc).await.unwrap_err();
    assert!(refusal.contains("Teacher"), "{refusal}");
    assert!(student.pc.news().is_empty());
}
