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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hold_comes_back_after_a_dropout_and_a_release_does_not() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    let eyes_up = Hold { lock_input: true, eyes_up: Some("Look at the board, please".into()) };
    teacher.handle.set_hold(&key, eyes_up);
    eventually("the screen is covered", || student.pc.scene().eyes_up.is_some()).await;
    let cover = student.pc.scene().eyes_up.unwrap();
    assert_eq!(
        (cover.from.as_str(), cover.text.as_str()),
        ("Ms Okonkwo", "Look at the board, please")
    );

    let mut scenes = student.pc.watch_scene();
    teacher.handle.reconnect();
    scenes.wait_for(|scene| scene.eyes_up.is_none()).await.unwrap();
    eventually("the cover is back", || student.pc.scene().eyes_up.is_some()).await;
    assert!(student.pc.is_locked());

    teacher.handle.set_hold(&key, Hold::default());
    eventually("everything is released", || !student.pc.is_locked()).await;
    teacher.handle.reconnect();
    student.sees("the console is back", |w| w.connected.len() == 1).await;
    assert!(!student.pc.is_locked() && student.pc.scene().eyes_up.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_teacher_at_a_time_has_the_mouse() {
    let first = Teacher::start_as("Ms Okonkwo", None).await;
    let second = Teacher::start_as("Mr Lind", None).await;
    let files = [&first, &second].map(|teacher| teacher.enrolment(Role::Teacher).into());
    let student = Student::start(3, files.to_vec()).await;
    let key = student.node.public_key();
    for teacher in [&first, &second] {
        teacher.handle.add_by_address(student.address()).await.unwrap();
    }
    let take = || Command::Help(HelpCommand::TakeControl(MonitorChoice::Primary));
    let click = InputEvent::Move { x: 1, y: 2 };

    // Without control, input goes nowhere.
    first.handle.send_input(&key, click);
    assert_eq!(first.handle.request(&key, take()).await, Ok(Reply::Done));
    assert!(student.pc.pressed().is_empty());
    student.sees("who has control", |w| w.control.as_deref() == Some("Ms Okonkwo")).await;

    let refused = second.handle.request(&key, take()).await.unwrap_err();
    assert_eq!(refused.to_string(), "Ms Okonkwo is controlling this PC");
    second.handle.send_input(&key, InputEvent::Move { x: 9, y: 9 });
    first.handle.send_input(&key, click);
    let arrived = Pressed::Input(click, MonitorChoice::Primary);
    eventually("the click arrives", || student.pc.pressed() == [arrived.clone()]).await;

    // Held keys are let go when control ends, however it ends.
    drop(first);
    let released = Pressed::Input(InputEvent::ReleaseAll, MonitorChoice::Primary);
    eventually("keys are released", || student.pc.pressed().last() == Some(&released)).await;
    assert_eq!(second.handle.request(&key, take()).await, Ok(Reply::Done));
    student.sees("the new holder", |w| w.control.as_deref() == Some("Mr Lind")).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_viewer_can_look_but_not_touch() {
    let (teacher, student, key) = connected(Role::Viewer).await;
    for command in [
        Command::Help(HelpCommand::TakeControl(MonitorChoice::Primary)),
        Command::Help(HelpCommand::Hold(locked())),
        Command::Help(HelpCommand::GetClipboard),
        message(1, "Hello", false),
    ] {
        let result = teacher.handle.request(&key, command).await;
        assert_eq!(result, Err(RequestError::Refused(Refusal::NeedsRole(Role::Teacher))));
    }
    teacher.handle.send_input(&key, InputEvent::Text('x'));
    // Answers come in order, so the input above has arrived by now.
    assert!(teacher.handle.request(&key, message(2, "Hi", false)).await.is_err());
    assert!(!student.pc.is_locked() && student.pc.pressed().is_empty());
    assert!(student.pc.scene().letters.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn messages_are_read_and_questions_answered() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    assert_eq!(
        teacher.handle.request(&key, message(1, "Save your work", false)).await,
        Ok(Reply::Done)
    );
    assert_eq!(teacher.handle.request(&key, question(2)).await, Ok(Reply::Done));
    let letters = student.pc.scene().letters;
    assert_eq!(letters.len(), 2);
    assert!(letters.iter().all(|letter| letter.from == "Ms Okonkwo" && letter.can_close));

    student.desk.student(StudentAction::Close(MessageId(1)));
    teacher
        .wait_for("the message is read", |event| {
            *event == ConsoleEvent::Closed { pc: key, id: MessageId(1) }
        })
        .await;

    // An answer that doesn't fit is ignored, and closing isn't an answer.
    let answer = Answer { choices: vec![1], text: "and dust".into() };
    student.desk.student(StudentAction::Answer {
        id: MessageId(2),
        answer: Answer { choices: vec![7], text: String::new() },
    });
    student.desk.student(StudentAction::Close(MessageId(2)));
    student.desk.student(StudentAction::Answer { id: MessageId(2), answer: answer.clone() });
    let event = teacher
        .wait_for("the answer", |event| matches!(event, ConsoleEvent::Answered { .. }))
        .await;
    assert_eq!(event, ConsoleEvent::Answered { pc: key, id: MessageId(2), answer });
    assert!(student.pc.scene().letters.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_message_can_stay_until_it_is_withdrawn() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    teacher.handle.request(&key, message(5, "Test in progress", true)).await.unwrap();
    assert!(student.pc.is_locked() && !student.pc.scene().letters[0].can_close);
    student.desk.student(StudentAction::Close(MessageId(5)));
    student.desk.student(StudentAction::RaiseHand(true));
    eventually("the hand is up", || student.pc.scene().hand_up).await;
    assert_eq!(student.pc.scene().letters.len(), 1, "it can't be closed");

    teacher.handle.request(&key, Command::Talk(TalkCommand::Withdraw(MessageId(5)))).await.unwrap();
    assert!(!student.pc.is_locked() && student.pc.scene().letters.is_empty());

    // Without its teacher, a message can't hold anyone up.
    teacher.handle.request(&key, message(6, "Test in progress", true)).await.unwrap();
    assert!(student.pc.is_locked());
    drop(teacher);
    eventually("the keyboard works again", || !student.pc.is_locked()).await;
    assert!(student.pc.scene().letters[0].can_close);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_answer_given_during_a_dropout_still_arrives() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    teacher.handle.request(&key, question(8)).await.unwrap();
    let mut scenes = student.pc.watch_scene();
    teacher.handle.reconnect();
    scenes.wait_for(|scene| scene.watching.connected.is_empty()).await.unwrap();
    let answer = Answer { choices: vec![0], text: String::new() };
    student.desk.student(StudentAction::Answer { id: MessageId(8), answer: answer.clone() });
    let expected = ConsoleEvent::Answered { pc: key, id: MessageId(8), answer };
    teacher.wait_for("the late answer", |event| *event == expected).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hands_go_up_and_down_on_both_sides() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    let hand =
        |raised| move |event: &ConsoleEvent| *event == ConsoleEvent::Hand { pc: key, raised };
    student.desk.student(StudentAction::RaiseHand(true));
    teacher.wait_for("the hand", hand(true)).await;
    // The console learns of it again when it comes back.
    teacher.handle.reconnect();
    teacher.wait_for("the hand again", hand(true)).await;
    eventually("it is connected", || teacher.handle.is_online(&key)).await;
    teacher.handle.request(&key, Command::Talk(TalkCommand::LowerHand)).await.unwrap();
    assert!(!student.pc.scene().hand_up);
    teacher.wait_for("the hand is down", hand(false)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_clipboard_and_keys_reach_the_pc() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    let ask = |command| teacher.handle.request(&key, Command::Help(command));
    ask(HelpCommand::SetClipboard("https://example.org".into())).await.unwrap();
    let copied = ask(HelpCommand::GetClipboard).await;
    assert_eq!(copied, Ok(Reply::Clipboard("https://example.org".into())));

    let alt_f4 =
        KeyStep::Press { modifiers: Modifiers { alt: true, ..Modifiers::default() }, key: 0x73 };
    ask(HelpCommand::PressKeys(vec![alt_f4.clone()])).await.unwrap();
    assert_eq!(student.pc.pressed(), [Pressed::Keys(vec![alt_f4.clone()])]);
    let refused = ask(HelpCommand::PressKeys(vec![alt_f4; 201])).await;
    assert_eq!(refused, Err(RequestError::Refused(Refusal::Unsupported)));
}
