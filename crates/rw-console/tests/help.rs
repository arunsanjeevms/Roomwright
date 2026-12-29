//! Helping, holding and talking, between real consoles and real student PCs on
//! this computer. Keyboards, mice and screens are made up.

mod common;

use std::time::{Duration, Instant};

use common::{Student, Teacher, connected, eventually};
use jiff::Timestamp;
use rw_console::{ConsoleEvent, LinkState, RequestError};
use rw_link::Identity;
use rw_proto::{
    Answer, Command, HelpCommand, Hold, InputEvent, KeyStep, Letter, LetterKind, LookCommand,
    MessageId, Modifiers, MonitorChoice, Refusal, Reply, Role, TalkCommand,
};
use rw_student::{Pressed, Scene, StudentAction};

fn locked() -> Hold {
    Hold { lock_input: true, eyes_up: None }
}

fn message(id: u64, text: &str, keep_open: bool) -> Command {
    let kind = LetterKind::Message { keep_open, lock_input: keep_open };
    Command::Talk(TalkCommand::Send(Letter { id: MessageId(id), text: text.into(), kind }))
}

/// Stays open and locks the keyboard meanwhile.
fn standing(id: u64) -> Letter {
    let kind = LetterKind::Message { keep_open: true, lock_input: true };
    Letter { id: MessageId(id), text: "Test in progress".into(), kind }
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

    student.pc.forget_shown();
    teacher.handle.reconnect();
    let was_free = || student.pc.has_shown(|scene| scene.eyes_up.is_none());
    eventually("the screen is free meanwhile", was_free).await;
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
    let mut first = Teacher::start_as("Ms Okonkwo", None).await;
    let mut second = Teacher::start_as("Mr Lind", None).await;
    let files = [&first, &second].map(|teacher| teacher.enrolment(Role::Teacher).into());
    let student = Student::start(3, files.to_vec()).await;
    let key = student.node.public_key();
    for teacher in [&mut first, &mut second] {
        teacher.handle.add_by_address(student.address()).await.unwrap();
        teacher.wait_for_link(key, LinkState::Online).await;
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
    // Each hears about the other, and what the other keeps in place.
    first.handle.set_hold(&key, Hold { lock_input: true, eyes_up: None });
    let is_other = |name: &'static str, locks_input| {
        move |event: &ConsoleEvent| {
            matches!(event, ConsoleEvent::Status { status, .. } if matches!(
                status.teachers.as_slice(),
                [other] if other.name == name && other.locks_input == locks_input && !other.eyes_up
            ))
        }
    };
    second.wait_for("who locks it", is_other("Ms Okonkwo", true)).await;
    first.wait_for("the colleague", is_other("Mr Lind", false)).await;
    first.handle.set_hold(&key, Hold::default());
    second.wait_for("it is open again", is_other("Ms Okonkwo", false)).await;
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
async fn a_message_that_stays_comes_back_after_a_dropout() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    teacher.handle.send_letter(&key, standing(5)).await.unwrap();
    assert!(student.pc.is_locked());
    student.pc.forget_shown();
    teacher.handle.reconnect();
    // Nobody holds the student up while the teacher is away.
    let lets_go = |scene: &Scene| scene.letters[0].can_close && scene.locked_by.is_none();
    eventually("the student can work meanwhile", || student.pc.has_shown(lets_go)).await;
    // It is back even if they have closed it in the meantime.
    student.desk.student(StudentAction::Close(MessageId(5)));
    let stays = |scene: Scene| scene.letters.len() == 1 && !scene.letters[0].can_close;
    eventually("it is back", || stays(student.pc.scene())).await;
    eventually("the keyboard rests again", || student.pc.is_locked()).await;

    // Taking it away works even while the connection is breaking.
    teacher.handle.reconnect();
    teacher.handle.withdraw(&key, MessageId(5));
    eventually("it is gone", || student.pc.scene().letters.is_empty()).await;
    student.sees("the console is back", |w| w.connected.len() == 1).await;
    assert!(student.pc.scene().letters.is_empty() && !student.pc.is_locked());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_message_its_console_has_forgotten_holds_nobody_up() {
    let folder = tempfile::TempDir::new().unwrap();
    let private = *Identity::generate().unwrap().private_bytes();
    let identity = || Identity::from_private(private.into()).unwrap();
    let mut teacher = Teacher::resume(folder, identity(), None).await;
    let student = Student::start(1, vec![teacher.enrolment(Role::Teacher).into()]).await;
    let key = student.node.public_key();
    teacher.handle.add_by_address(student.address()).await.unwrap();
    teacher.wait_for_link(key, LinkState::Online).await;
    teacher.handle.send_letter(&key, standing(5)).await.unwrap();
    assert!(student.pc.is_locked());

    // The console is closed and opened again. It no longer knows the message.
    let Teacher { console, handle, folder, .. } = teacher;
    drop(handle);
    console.stop().await;
    let mut teacher = Teacher::resume(folder, identity(), None).await;
    teacher.wait_for_link(key, LinkState::Online).await;
    student.sees("the teacher is back", |w| w.connected.len() == 1).await;
    let scene = student.pc.scene();
    assert!(scene.letters[0].can_close && !student.pc.is_locked());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_message_that_stays_is_shown_before_all_others() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    teacher.handle.request(&key, message(1, "Hello", false)).await.unwrap();
    teacher.handle.request(&key, question(2)).await.unwrap();
    teacher.handle.send_letter(&key, standing(3)).await.unwrap();
    let order = |student: &Student| -> Vec<u64> {
        student.pc.scene().letters.iter().map(|received| received.letter.id.0).collect()
    };
    assert_eq!(order(&student), [3, 1, 2]);
    teacher.handle.withdraw(&key, MessageId(3));
    eventually("the others are left", || order(&student) == [1, 2]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_teacher_hears_of_failures_and_the_log_keeps_the_words() {
    let (mut teacher, _student, key) = connected(Role::Viewer).await;
    // Until its first answer, a PC may be asked twice for what is kept in place.
    teacher.handle.request(&key, Command::Look(LookCommand::StopWall)).await.unwrap();
    teacher.handle.set_hold(&key, locked());
    let failed =
        teacher.wait_for("the failure", |event| matches!(event, ConsoleEvent::Failed { .. })).await;
    let reason = "this needs the Teacher role".to_owned();
    assert_eq!(failed, ConsoleEvent::Failed { pc: key, action: "help.lock", reason });

    let result = teacher.handle.request(&key, message(1, "Save  your\nwork", false)).await;
    assert!(result.is_err());
    let password = Command::Help(HelpCommand::SetClipboard("hunter2".into()));
    assert!(teacher.handle.request(&key, password).await.is_err());
    let log = teacher.handle.actions(Timestamp::MIN, Timestamp::MAX, 9).unwrap();
    let kept: Vec<(&str, &str)> = log
        .iter()
        .map(|action| (action.record.action.as_str(), action.record.detail.as_str()))
        .collect();
    let expected =
        [("help.clipboard.set", ""), ("talk.message", "Save your work"), ("help.lock", "")];
    assert_eq!(kept, expected);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_answer_given_during_a_dropout_still_arrives() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    teacher.handle.request(&key, question(8)).await.unwrap();
    student.pc.forget_shown();
    teacher.handle.reconnect();
    let was_alone = || student.pc.has_shown(|scene| scene.watching.connected.is_empty());
    eventually("the connection is gone", was_alone).await;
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
