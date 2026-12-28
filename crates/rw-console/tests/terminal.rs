//! A teacher types into the command line of a student PC from afar.

mod common;

use std::time::Duration;

use common::{Student, Teacher, connected, eventually};
use jiff::Timestamp;
use rw_console::{ConsoleEvent, RequestError};
use rw_proto::{
    Command, PIECE_SIZE, PublicKey, Refusal, Role, RunCommand, Shell, TerminalCommand,
    TerminalEvent, TerminalId, TerminalSize,
};

const ID: TerminalId = TerminalId(7);

fn open(id: TerminalId) -> Command {
    let (shell, size) = (Shell::CommandPrompt, TerminalSize::new(100, 30));
    Command::Terminal(TerminalCommand::Open { id, shell, size })
}

fn type_in(teacher: &Teacher, pc: &PublicKey, keys: &str) {
    let keys = keys.to_owned();
    teacher.handle.send(pc, &Command::Terminal(TerminalCommand::Type { id: ID, keys }));
}

/// The next piece of output, which isn't confirmed yet.
async fn next_piece(teacher: &mut Teacher, id: TerminalId) -> Vec<u8> {
    let is_output = |event: &ConsoleEvent| {
        matches!(event, ConsoleEvent::Terminal {
            event: TerminalEvent::Output { id: whose, .. }, ..
        } if *whose == id)
    };
    match teacher.wait_for("output", is_output).await {
        ConsoleEvent::Terminal { event: TerminalEvent::Output { piece, .. }, .. } => piece.into(),
        other => panic!("that isn't output: {other:?}"),
    }
}

/// Reads until there is something like this, and lets more come all the time.
async fn read_until(teacher: &mut Teacher, pc: &PublicKey, wanted: &str) -> String {
    let mut seen = Vec::new();
    loop {
        seen.extend(next_piece(teacher, ID).await);
        let command = TerminalCommand::Seen { id: ID, pieces: 1 };
        teacher.handle.send(pc, &Command::Terminal(command));
        let text = String::from_utf8_lossy(&seen);
        if text.contains(wanted) {
            return text.into_owned();
        }
    }
}

async fn ended(teacher: &mut Teacher, id: TerminalId) {
    let is_end = |event: &ConsoleEvent| matches!(event, ConsoleEvent::Terminal { event, .. } if *event == TerminalEvent::Ended(id));
    teacher.wait_for("the end", is_end).await;
}

async fn sees_command_line(student: &Student, names: &[&str]) {
    student.sees("who has a command line", |watching| watching.command_line == names).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_run_and_the_student_knows() {
    let (mut teacher, student, pc) = connected(Role::Admin).await;
    teacher.handle.request(&pc, open(ID)).await.unwrap();
    sees_command_line(&student, &["Ms Okonkwo"]).await;
    read_until(&mut teacher, &pc, "Users\\student1>").await;
    type_in(&teacher, &pc, "hostname\r");
    read_until(&mut teacher, &pc, "\r\nPC-01\r\n").await;

    // It ends by itself.
    type_in(&teacher, &pc, "exit\r");
    ended(&mut teacher, ID).await;
    sees_command_line(&student, &[]).await;
    assert_eq!(student.pc.open_shells(), 0);

    // The log knows about it, but not what was typed.
    let log = teacher.handle.actions(Timestamp::MIN, Timestamp::MAX, 10).unwrap();
    let record = &log.first().expect("nothing was logged").record;
    let logged = (record.action.as_str(), record.detail.as_str(), record.actor.as_str());
    assert_eq!(logged, ("terminal.open", "Command Prompt", "Ms Okonkwo"));
    assert_eq!(log.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_administrator_may_open_one() {
    let (teacher, student, pc) = connected(Role::Teacher).await;
    let refused = teacher.handle.request(&pc, open(ID)).await.unwrap_err();
    assert_eq!(refused, RequestError::Refused(Refusal::NeedsRole(Role::Admin)));
    assert_eq!(student.pc.open_shells(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flood_of_output_waits_for_the_teacher() {
    let (mut teacher, _student, pc) = connected(Role::Admin).await;
    teacher.handle.request(&pc, open(ID)).await.unwrap();
    read_until(&mut teacher, &pc, "student1>").await;
    type_in(&teacher, &pc, "count 20000\r");
    // Nothing is confirmed, so it stops soon.
    let mut seen = Vec::new();
    let pieces = 8;
    for _ in 0..pieces {
        let piece = next_piece(&mut teacher, ID).await;
        assert!(piece.len() <= PIECE_SIZE, "{}", piece.len());
        seen.extend(piece);
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let is_output = |event: ConsoleEvent| {
        matches!(event, ConsoleEvent::Terminal { event: TerminalEvent::Output { .. }, .. })
    };
    while let Ok(event) = teacher.events.try_recv() {
        assert!(!is_output(event), "there is more without a word from the teacher");
    }
    // Everything else goes on in the meantime, and then nothing is missing.
    let programs = Command::Run(RunCommand::Programs);
    teacher.handle.request(&pc, programs).await.unwrap();
    let more = TerminalCommand::Seen { id: ID, pieces };
    teacher.handle.send(&pc, &Command::Terminal(more));
    let text = String::from_utf8(seen).unwrap();
    let text = text + &read_until(&mut teacher, &pc, "\n20000\r\n").await;
    let numbers = text.lines().filter_map(|line| line.trim_end().parse::<u32>().ok());
    assert!(numbers.eq(1..=20_000));
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_and_dropouts_end_it() {
    let (mut teacher, student, pc) = connected(Role::Admin).await;
    let ids: Vec<_> = (1..=5).map(TerminalId).collect();
    for id in &ids[..4] {
        teacher.handle.request(&pc, open(*id)).await.unwrap();
    }
    // There is a limit, and nobody gets the same one twice.
    teacher.handle.request(&pc, open(ids[4])).await.unwrap_err();
    assert_eq!(student.pc.open_shells(), 4);
    let close = Command::Terminal(TerminalCommand::Close(ids[0]));
    teacher.handle.request(&pc, close).await.unwrap();
    eventually("it is closed", || student.pc.open_shells() == 3).await;
    teacher.handle.request(&pc, open(ids[1])).await.unwrap_err();

    // Even while its output waits for a teacher who doesn't read it.
    let keys = "count 20000\r".to_owned();
    let flood = Command::Terminal(TerminalCommand::Type { id: ids[1], keys });
    teacher.handle.request(&pc, flood).await.unwrap();
    teacher.reconnect(pc).await;
    eventually("they are closed", || student.pc.open_shells() == 0).await;
    sees_command_line(&student, &[]).await;
    teacher.handle.request(&pc, open(ids[1])).await.unwrap();

    // Typing into one that is gone does no harm.
    let keys = "dir\r".to_owned();
    let lost = Command::Terminal(TerminalCommand::Type { id: ids[3], keys });
    teacher.handle.request(&pc, lost).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pc_that_cannot_open_one_says_why() {
    let (teacher, student, pc) = connected(Role::Admin).await;
    student.pc.break_down(Some("Windows doesn't allow it here"));
    let refused = teacher.handle.request(&pc, open(ID)).await.unwrap_err();
    assert_eq!(refused.to_string(), "Windows doesn't allow it here");
    sees_command_line(&student, &[]).await;
    student.pc.break_down(None);
    teacher.handle.request(&pc, open(ID)).await.unwrap();
}
