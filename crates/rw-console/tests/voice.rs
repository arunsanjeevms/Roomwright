//! A teacher speaks to students and with them, over real connections. The voices are
//! single tones, and nothing is recorded from a microphone or played.

mod common;

use std::sync::{Arc, Mutex};

use common::{Student, Teacher, eventually};
use rw_console::{
    CallEnd, CallStage, ConsoleEvent, Hears, LinkState, Recorded, RecordedAs, RecordingSettings,
    Sound,
};
use rw_media::voice::{Listener, SoundError, Tone, pitch};
use rw_proto::{Command, HelpCommand, Hold, MonitorChoice, PublicKey, Role};
use rw_record::{FilmError, FilmFile, Pair, RecordingKey, Sound as Conversation};
use rw_store::ActionLog;
use rw_student::{Deed, StudentAction, VoiceStage};

const TEACHERS: u32 = 700;
const STUDENTS: u32 = 300;

/// How high the voice is that comes out of the teacher's loudspeakers.
type Heard = Arc<Mutex<Option<u32>>>;

fn sound() -> (Sound, Heard) {
    let heard = Heard::default();
    let note = Arc::clone(&heard);
    let sound = Sound {
        microphone: Arc::new(|| Ok(Box::new(Tone::new(TEACHERS)))),
        speaker: Arc::new(move || {
            let note = Arc::clone(&note);
            Ok(Box::new(Listener::new(|| 55, move |moment| *note.lock().unwrap() = pitch(moment))))
        }),
    };
    (sound, heard)
}

fn is_near(heard: Option<u32>, wanted: u32) -> bool {
    heard.is_some_and(|heard| heard.abs_diff(wanted) * 15 < wanted)
}

struct Class {
    teacher: Teacher,
    /// What the teacher hears.
    heard: Heard,
    students: Vec<Student>,
    keys: Vec<PublicKey>,
}

impl Class {
    async fn start(count: u32) -> Self {
        Self::start_as(Role::Teacher, count).await
    }

    async fn start_as(role: Role, count: u32) -> Self {
        let (sound, heard) = sound();
        let teacher = Teacher::start_with("Ms Okonkwo", None, sound).await;
        let mut class = Self { teacher, heard, students: Vec::new(), keys: Vec::new() };
        let file = class.teacher.enrolment(role);
        for seed in 1..=count {
            let student = Student::start(seed, vec![file.clone().into()]).await;
            class.keys.push(student.node.public_key());
            class.teacher.handle.add_by_address(student.address()).await.unwrap();
            class.students.push(student);
        }
        for key in class.keys.clone() {
            class.teacher.wait_for_link(key, LinkState::Online).await;
        }
        class
    }

    fn hears_teacher(&self, at: usize) -> bool {
        is_near(self.students[at].pc.heard(), TEACHERS)
    }

    fn hears_student(&self) -> bool {
        is_near(*self.heard.lock().unwrap(), STUDENTS)
    }

    fn stage(&self, at: usize) -> Option<VoiceStage> {
        self.students[at].pc.scene().voice.map(|voice| voice.stage)
    }

    fn hears(&self, at: usize) -> Option<Hears> {
        self.teacher.handle.voice()?.listeners.get(&self.keys[at]).cloned()
    }

    /// The first student is called and takes it.
    async fn talk(&self) {
        self.teacher.handle.call(&self.keys[0]);
        eventually("it rings", || self.stage(0) == Some(VoiceStage::Ringing)).await;
        self.students[0].desk.student(StudentAction::TakeCall);
        eventually("the student hears the teacher", || self.hears_teacher(0)).await;
        eventually("the teacher hears the student", || self.hears_student()).await;
    }

    async fn call_ends(&mut self, why: CallEnd) {
        let is_end = |event: &ConsoleEvent| matches!(event, ConsoleEvent::CallEnded { .. });
        let end = self.teacher.wait_for("the end of the call", is_end).await;
        let ConsoleEvent::CallEnded { pc, why: reason } = end else { unreachable!() };
        assert_eq!((pc, reason), (self.keys[0], why));
        assert_eq!(self.teacher.handle.voice(), None);
    }

    /// Nobody is heard any more, and the student's microphone is closed.
    async fn is_quiet(&self) {
        let pc = &self.students[0].pc;
        eventually("the microphone is off", || !pc.is_listened_to()).await;
        eventually("the teacher is silent", || pc.heard().is_none()).await;
        eventually("the student sees that", || pc.scene().voice.is_none()).await;
    }

    async fn recorded(&self) -> Recorded {
        let last = || self.teacher.handle.recordings().unwrap().into_iter().next();
        let is_done = || last().is_some_and(|it| it.entry.length.is_some());
        eventually("the recording is finished", is_done).await;
        last().unwrap()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_class_hears_the_teacher_until_it_is_over() {
    let class = Class::start(3).await;
    let teacher = &class.teacher.handle;
    teacher.speak_to(&class.keys[..2]).unwrap();
    for at in [0, 1] {
        eventually("they hear the teacher", || class.hears_teacher(at)).await;
        let voice = class.students[at].pc.scene().voice.unwrap();
        assert_eq!((voice.from.as_str(), voice.stage), ("Ms Okonkwo", VoiceStage::Speech));
        eventually("the teacher knows", || class.hears(at) == Some(Hears::At(40))).await;
    }
    let third = &class.students[2].pc;
    assert!(third.heard().is_none() && third.scene().voice.is_none());
    assert!(class.hears(2).is_none());
    assert!(teacher.voice_levels().0 > 0);

    teacher.mute(true);
    assert!(teacher.voice().unwrap().is_muted);
    eventually("it is silent", || class.students[0].pc.heard().is_none()).await;
    assert_eq!(class.stage(0), Some(VoiceStage::Speech));
    teacher.mute(false);
    eventually("the teacher goes on", || class.hears_teacher(0)).await;

    // Somebody else instead.
    teacher.speak_to(&class.keys[2..]).unwrap();
    eventually("the third one hears it", || class.hears_teacher(2)).await;
    class.is_quiet().await;
    teacher.stop_speaking();
    assert_eq!(teacher.voice(), None);
    eventually("it is over", || class.stage(2).is_none() && third.heard().is_none()).await;
    for student in &class.students {
        assert!(!student.pc.is_listened_to());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whoever_comes_later_hears_the_rest() {
    let mut class = Class::start(2).await;
    let off = class.students.pop().unwrap().switch_off().await;
    class.teacher.wait_for_link(class.keys[1], LinkState::Offline).await;
    class.teacher.handle.speak_to(&class.keys).unwrap();
    eventually("the first one hears it", || class.hears_teacher(0)).await;
    assert_eq!(class.hears(1), Some(Hears::NotYet));

    class.students.push(off.switch_on().await);
    class.teacher.handle.reconnect();
    eventually("the late one hears it", || class.hears_teacher(1)).await;
    eventually("the teacher knows", || class.hears(1) == Some(Hears::At(40))).await;
    eventually("the first one still does", || class.hears_teacher(0)).await;

    class.teacher.handle.forget(&class.keys[1]).unwrap();
    assert!(class.hears(1).is_none());
    eventually("a removed PC doesn't", || class.students[1].pc.heard().is_none()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_teacher_knows_who_hears_nothing() {
    let class = Class::start(1).await;
    class.students[0].pc.set_volume(0);
    class.teacher.handle.speak_to(&class.keys).unwrap();
    eventually("the sound is off", || class.hears(0) == Some(Hears::At(0))).await;
    class.students[0].pc.set_volume(30);
    eventually("it is on again", || class.hears(0) == Some(Hears::At(30))).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_missing_microphone_is_no_secret() {
    let teacher = Teacher::start(None).await;
    teacher.handle.speak_to(&[]).unwrap();
    let problem = || teacher.handle.voice().unwrap().problem;
    let reason = SoundError::NoMicrophone.to_string();
    eventually("the teacher knows", || problem().as_ref() == Some(&reason)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_is_heard_before_they_accept() {
    let mut class = Class::start(1).await;
    let pc = Arc::clone(&class.students[0].pc);
    class.teacher.handle.call(&class.keys[0]);
    eventually("it rings", || class.stage(0) == Some(VoiceStage::Ringing)).await;
    let call = || class.teacher.handle.voice().unwrap().call.unwrap();
    assert_eq!(call().stage, CallStage::Ringing);
    // Recording can't begin before the conversation does.
    class.teacher.handle.record_call(true);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!pc.is_listened_to() && pc.heard().is_none() && call().recording.is_none());
    assert_eq!(*class.heard.lock().unwrap(), None);

    class.students[0].desk.student(StudentAction::TakeCall);
    eventually("the student hears the teacher", || class.hears_teacher(0)).await;
    eventually("the teacher hears the student", || class.hears_student()).await;
    assert!(pc.is_listened_to());
    assert_eq!(class.stage(0), Some(VoiceStage::Talking));
    assert!(matches!(call().stage, CallStage::Talking { .. }));
    let (own, theirs) = class.teacher.handle.voice_levels();
    assert!(own > 0 && theirs > 0);

    class.students[0].desk.student(StudentAction::EndCall);
    class.call_ends(CallEnd::HungUp).await;
    class.is_quiet().await;

    // Another one, which the teacher ends.
    class.talk().await;
    class.teacher.handle.stop_speaking();
    assert_eq!(class.teacher.handle.voice(), None);
    class.is_quiet().await;

    let folder = class.teacher.folder;
    drop(class.teacher.handle);
    class.teacher.console.stop().await;
    let log = ActionLog::open(folder.path().join("actions.redb")).unwrap();
    let log = log.between(jiff::Timestamp::MIN, jiff::Timestamp::MAX, 100).unwrap();
    let mut words: Vec<&str> = log.iter().map(|it| it.record.action.as_str()).collect();
    words.retain(|word| word.starts_with("voice."));
    words.sort_unstable();
    assert_eq!(
        words,
        [
            "voice.accepted",
            "voice.accepted",
            "voice.call",
            "voice.call",
            "voice.end",
            "voice.hung-up"
        ]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_student_may_refuse() {
    let mut class = Class::start(1).await;
    class.teacher.handle.call(&class.keys[0]);
    eventually("it rings", || class.stage(0) == Some(VoiceStage::Ringing)).await;
    class.students[0].desk.student(StudentAction::EndCall);
    class.call_ends(CallEnd::Declined).await;
    class.is_quiet().await;

    // Somebody who came too late finds out that the teacher called.
    class.teacher.handle.call(&class.keys[0]);
    eventually("it rings", || class.stage(0) == Some(VoiceStage::Ringing)).await;
    class.teacher.handle.stop_speaking();
    let news = || class.students[0].pc.news();
    let is_it = || news().iter().any(|it| matches!(it.deed, Deed::WantedToTalk));
    eventually("the student knows of it", is_it).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lost_connection_ends_a_call_and_closes_the_microphone() {
    let mut class = Class::start(1).await;
    class.talk().await;
    class.teacher.handle.reconnect();
    class.call_ends(CallEnd::Lost).await;
    class.is_quiet().await;

    class.teacher.wait_for_link(class.keys[0], LinkState::Online).await;
    class.talk().await;
    let Class { teacher, students, .. } = class;
    drop(teacher.handle);
    teacher.console.stop().await;
    let pc = &students[0].pc;
    let is_over = || !pc.is_listened_to() && pc.heard().is_none() && pc.scene().voice.is_none();
    eventually("a closed console hears nobody", is_over).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_needs_somebody_who_can_answer() {
    let mut class = Class::start(1).await;
    let hold = Hold { lock_input: true, eyes_up: None };
    class.teacher.handle.set_hold(&class.keys[0], hold.clone());
    let pc = Arc::clone(&class.students[0].pc);
    eventually("the PC is locked", || pc.is_locked()).await;
    class.teacher.handle.call(&class.keys[0]);
    let is_end = |event: &ConsoleEvent| {
        matches!(event, ConsoleEvent::CallEnded { why: CallEnd::Refused(_), .. })
    };
    class.teacher.wait_for("a refusal", is_end).await;
    assert!(pc.scene().voice.is_none());

    // Whoever can't hang up any more is no longer listened to.
    class.teacher.handle.set_hold(&class.keys[0], Hold::default());
    eventually("the PC is free", || !pc.is_locked()).await;
    class.talk().await;
    class.teacher.handle.set_hold(&class.keys[0], hold);
    class.call_ends(CallEnd::NotFree).await;
    class.is_quiet().await;

    // The class can be spoken to all the same.
    class.teacher.handle.speak_to(&class.keys).unwrap();
    eventually("they hear the teacher", || class.hears_teacher(0)).await;
}

/// Otherwise a teacher could click on "Accept" with the student's mouse.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_accepts_in_a_students_place() {
    let mut class = Class::start(1).await;
    let key = class.keys[0];
    let pc = Arc::clone(&class.students[0].pc);
    let control = |on| {
        Command::Help(match on {
            true => HelpCommand::TakeControl(MonitorChoice::Primary),
            false => HelpCommand::EndControl,
        })
    };
    let is_refused = |event: &ConsoleEvent| {
        matches!(event, ConsoleEvent::CallEnded { why: CallEnd::Refused(_), .. })
    };
    class.teacher.handle.request(&key, control(true)).await.unwrap();
    class.teacher.handle.call(&key);
    class.teacher.wait_for("a refusal", is_refused).await;
    class.teacher.handle.request(&key, control(false)).await.unwrap();

    class.teacher.handle.call(&key);
    eventually("it rings", || class.stage(0) == Some(VoiceStage::Ringing)).await;
    class.teacher.handle.request(&key, control(true)).await.unwrap();
    class.call_ends(CallEnd::NotFree).await;
    class.students[0].desk.student(StudentAction::TakeCall);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!pc.is_listened_to());
    class.teacher.handle.request(&key, control(false)).await.unwrap();

    // A teacher may help while they talk. The student still has their own mouse.
    class.talk().await;
    class.teacher.handle.request(&key, control(true)).await.unwrap();
    assert!(class.hears_student() && class.stage(0) == Some(VoiceStage::Talking));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn who_may_only_look_can_not_speak() {
    let mut class = Class::start_as(Role::Viewer, 1).await;
    class.teacher.handle.speak_to(&class.keys).unwrap();
    let is_refused = || matches!(class.hears(0), Some(Hears::Nothing(_)));
    eventually("speaking is refused", is_refused).await;
    class.teacher.handle.call(&class.keys[0]);
    let is_end = |event: &ConsoleEvent| {
        matches!(event, ConsoleEvent::CallEnded { why: CallEnd::Refused(_), .. })
    };
    class.teacher.wait_for("a refusal", is_end).await;
    let pc = &class.students[0].pc;
    assert!(pc.scene().voice.is_none() && pc.heard().is_none() && !pc.is_listened_to());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_teachers_do_not_speak_at_once() {
    let first = Teacher::start_with("Ms Okonkwo", None, sound().0).await;
    let mut second = Teacher::start_with("Mr Lindqvist", None, sound().0).await;
    let consoles = [&first, &second].map(|it| it.enrolment(Role::Teacher).into());
    let student = Student::start(1, consoles.into()).await;
    let key = student.node.public_key();
    for teacher in [&first, &second] {
        teacher.handle.add_by_address(student.address()).await.unwrap();
    }
    second.wait_for_link(key, LinkState::Online).await;
    eventually("both are connected", || student.pc.watching().connected.len() == 2).await;

    first.handle.speak_to(&[key]).unwrap();
    let is_heard = || is_near(student.pc.heard(), TEACHERS);
    eventually("the first one is heard", is_heard).await;
    second.handle.call(&key);
    let is_end = |event: &ConsoleEvent| matches!(event, ConsoleEvent::CallEnded { .. });
    let end = second.wait_for("a refusal", is_end).await;
    let ConsoleEvent::CallEnded { why: CallEnd::Refused(why), .. } = end else { panic!("{end:?}") };
    assert!(why.contains("Ms Okonkwo"), "{why}");
    assert_eq!(student.pc.scene().voice.unwrap().from, "Ms Okonkwo");

    first.handle.stop_speaking();
    eventually("the first one is done", || student.pc.scene().voice.is_none()).await;
    second.handle.speak_to(&[key]).unwrap();
    let is_second = || student.pc.scene().voice.is_some_and(|it| it.from == "Mr Lindqvist");
    eventually("the second one speaks", is_second).await;
    eventually("the second one is heard", is_heard).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_conversation_is_recorded_only_while_the_student_sees_it() {
    let class = Class::start(1).await;
    let teacher = &class.teacher.handle;
    class.talk().await;
    assert!(teacher.recordings().unwrap().is_empty());

    teacher.record_call(true);
    let is_shown = || class.students[0].pc.scene().voice.is_some_and(|it| it.is_recorded);
    eventually("the student sees that", is_shown).await;
    let recording = || teacher.voice()?.call?.recording;
    eventually("it has begun", || recording().is_some_and(|it| it.since.is_some())).await;
    eventually("something is written", || recording().is_some_and(|it| it.bytes > 100_000)).await;
    teacher.record_call(false);
    assert_eq!(recording(), None);
    eventually("the student sees the end", || !is_shown()).await;
    assert_eq!(class.stage(0), Some(VoiceStage::Talking));

    let recorded = class.recorded().await;
    assert_eq!((recorded.entry.name.as_str(), recorded.is_running), ("LAB-01", false));
    assert_eq!(recorded.entry.what, RecordedAs::Voices);
    assert_eq!(recorded.entry.path.extension().unwrap(), "wav");
    let mut sound = Conversation::open_path(&recorded.entry.path, &[]).unwrap();
    assert!(sound.is_finished() && sound.title().contains("LAB-01"));
    let length = sound.length();
    assert_eq!(Some(length), recorded.entry.length);
    assert!((1000..9000).contains(&length), "{length} ms");
    // The teacher is on the left and the student on the right.
    let side = |pairs: &[Pair], side: usize| pitch(&std::array::from_fn(|at| pairs[at][side]));
    let steady = |sound: &mut Conversation<FilmFile>, at: u64| {
        let pairs = sound.read(at * 640, 640).unwrap();
        is_near(side(&pairs, 0), TEACHERS) && is_near(side(&pairs, 1), STUDENTS)
    };
    let moments = sound.pairs() / 640;
    let good = (0..moments).filter(|at| steady(&mut sound, *at)).count();
    assert!(good as u64 * 10 > moments * 7, "{good} of {moments}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_encrypted_conversation_opens_only_with_its_key() {
    let mut class = Class::start(1).await;
    let encrypt = RecordingSettings { encrypt: true, ..RecordingSettings::default() };
    class.teacher.handle.set_recording(encrypt).unwrap();
    class.talk().await;
    // Without a password it is not recorded at all, and nobody is told that it is.
    class.teacher.handle.record_call(true);
    let is_failure = |event: &ConsoleEvent| {
        matches!(event, ConsoleEvent::Failed { action: "voice.record.start", reason, .. }
            if reason.contains("password"))
    };
    class.teacher.wait_for("the reason", is_failure).await;
    let is_shown = || class.students[0].pc.scene().voice.is_some_and(|it| it.is_recorded);
    eventually("the student sees that", || !is_shown()).await;
    let teacher = &class.teacher.handle;
    assert!(teacher.recordings().unwrap().is_empty());

    let secret = RecordingKey::new("blue whale 7").unwrap();
    teacher.set_recording_keys(Some(secret.clone()), Vec::new());
    teacher.record_call(true);
    let recording = || teacher.voice()?.call?.recording;
    eventually("something is written", || recording().is_some_and(|it| it.bytes > 50_000)).await;
    // Hanging up finishes the file.
    class.students[0].desk.student(StudentAction::EndCall);
    let recorded = class.recorded().await;
    let path = &recorded.entry.path;
    assert!(recorded.entry.is_sealed && path.extension().is_some_and(|it| it == "rwrec"));
    assert!(matches!(Conversation::open_path(path, &[]), Err(FilmError::Locked(_))));
    assert!(Conversation::open_path(path, &[secret]).unwrap().is_finished());

    // Saved for somebody else, it is an ordinary file.
    let copy = class.teacher.folder.path().join("copy.wav");
    assert!(teacher.copy_recording(recorded.id, &copy, |_| true).unwrap());
    let length = Conversation::open_path(&copy, &[]).unwrap().length();
    assert_eq!(Some(length), recorded.entry.length);
}
