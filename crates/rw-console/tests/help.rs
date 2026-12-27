//! Helping, holding and talking, between real consoles and real student PCs on
//! this computer. Keyboards, mice and screens are made up.

mod common;

use std::time::{Duration, Instant};

use common::{Student, Teacher, connected, eventually};
use rw_console::{ConsoleEvent, RequestError};
use rw_proto::{
    Answer, Command, HelpCommand, Hold, InputEvent, KeyStep, Letter, LetterKind, MessageId,
    Modifiers, MonitorChoice, Refusal, Reply, Role, TalkCommand,
};
use rw_student::{Pressed, StudentAction};

fn locked() -> Hold {
    Hold { lock_input: true, eyes_up: None }
}

fn message(id: u64, text: &str, keep_open: bool) -> Command {
    let kind = LetterKind::Message { keep_open, lock_input: keep_open };
    Command::Talk(TalkCommand::Send(Letter { id: MessageId(id), text: text.into(), kind }))
}

fn question(id: u64) -> Command {
    let choices = vec!["Evaporation".into(), "Condensation".into()];
    let kind = LetterKind::Question { choices, several: false, own_words: true };
    let text = "What makes clouds?".into();
    Command::Talk(TalkCommand::Send(Letter { id: MessageId(id), text, kind }))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lock_ends_when_the_console_goes_away() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    teacher.handle.set_hold(&key, locked());
    eventually("the keyboard is locked", || student.pc.is_locked()).await;
    assert_eq!(student.pc.scene().locked_by.as_deref(), Some("Ms Okonkwo"));
    teacher
        .wait_for(
            "the console knows",
            |event| matches!(event, ConsoleEvent::Status { status, .. } if status.locked),
        )
        .await;

    // No goodbye and no "unlock": the whole console is gone at once.
    let began = Instant::now();
    drop(teacher);
    eventually("the keyboard works again", || !student.pc.is_locked()).await;
    assert!(began.elapsed() < Duration::from_secs(3));
    assert_eq!(student.pc.scene().locked_by, None);
}
