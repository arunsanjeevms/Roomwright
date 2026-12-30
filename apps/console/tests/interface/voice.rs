//! The teacher's voice, for the class and in a conversation. The voices are single tones,
//! and nothing is recorded from a microphone or played.

use roomwright_console::{
    app::NewFile,
    ui::{PlayerState, VoiceState},
};
use rw_console::RecordedAs;
use rw_record::Sound;
use rw_student::{Deed, StudentAction, VoiceStage};
use slint::{Model, platform::Key};

use crate::teacher::{Student, Teacher, centre};

const TEACHERS: u32 = 700;
const STUDENTS: u32 = 300;

fn is_near(heard: Option<u32>, wanted: u32) -> bool {
    heard.is_some_and(|heard| heard.abs_diff(wanted) * 15 < wanted)
}

impl Student {
    fn hears_teacher(&self) -> bool {
        is_near(self.pc.heard(), TEACHERS)
    }

    fn call(&self) -> Option<VoiceStage> {
        self.pc.scene().voice.map(|voice| voice.stage)
    }
}

impl Teacher {
    /// What the bar above the board says about the teacher's voice.
    fn voice(&self) -> String {
        self.app.window().get_voice().text.into()
    }

    fn voices(&self) -> Vec<VoiceState> {
        self.desks().iter().map(|desk| desk.voice).collect()
    }

    fn hears(&self, wanted: u32) -> bool {
        is_near(*self.heard.lock().unwrap(), wanted)
    }

    /// Calls the student who is chosen, and they accept.
    fn talk_with(&self, student: &Student) {
        self.with_control_and_shift("j");
        self.until("it rings", || student.call() == Some(VoiceStage::Ringing));
        student.desk.student(StudentAction::TakeCall);
        self.until("they talk", || self.app.window().get_voice().talking);
    }
}

#[test]
fn the_teacher_speaks_to_the_class_and_sees_who_hears_it() {
    let (teacher, students) = Teacher::with_class(3);
    let window = teacher.app.window();
    students[1].pc.set_volume(0);
    teacher.click("Speak to them");
    teacher.until("everyone hears it", || students.iter().all(Student::hears_teacher));
    let text = "2 of 3 students hear you · LAB-02's sound is off";
    teacher.until("the bar says so", || teacher.voice() == text);
    assert!(window.get_voice().warns);
    let one_is_deaf = [VoiceState::None, VoiceState::Deaf, VoiceState::None];
    assert_eq!(teacher.voices(), one_is_deaf);
    teacher.until("the teacher sees how loud they are", || window.get_voice_own() > 0.5);
    assert_eq!(window.get_voice_theirs(), 0.0);

    students[1].pc.set_volume(30);
    teacher.until("all is well", || teacher.voice() == "3 students hear you");
    assert_eq!(teacher.voices(), [VoiceState::None; 3]);
    assert!(!window.get_voice().warns);

    // Muted, the bar stays: the microphone could come back at any time.
    teacher.click("Mute");
    teacher.until("the bar says so", || teacher.voice() == "Your microphone is muted");
    teacher.until("nobody hears anything", || {
        students.iter().all(|student| student.pc.heard().is_none())
    });
    teacher.until("the meter is down", || window.get_voice_own() == 0.0);
    teacher.main().key(Key::F8);
    teacher.until("they hear it again", || students.iter().all(Student::hears_teacher));

    teacher.click("Stop speaking");
    teacher.until("it is over", || students.iter().all(|student| student.call().is_none()));
    teacher.until("the bar is gone", || !window.get_voice().on);
    assert!(!teacher.sees("Stop speaking to them"));

    // Whoever is chosen hears it alone.
    teacher.click("LAB-03");
    teacher.with_control("j");
    teacher.until("one hears it", || students[2].hears_teacher());
    teacher.until("the bar says so", || teacher.voice() == "LAB-03 hears you");
    assert!(students[0].call().is_none());
    teacher.with_control("j");
    teacher.until("it is over", || students[2].call().is_none());
    teacher.close();
}

#[test]
fn a_conversation_is_held_recorded_and_heard_again() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    let first = &students[0];
    teacher.click("LAB-01");
    teacher.click("Talk with this student");
    teacher.until("it rings", || first.call() == Some(VoiceStage::Ringing));
    assert_eq!(teacher.voice(), "Calling LAB-01… · You hear each other once they accept");
    assert_eq!(teacher.voices(), [VoiceState::Calling, VoiceState::None]);
    assert!(!teacher.sees("Mute") && !teacher.sees("Record the conversation"));
    assert!(!first.pc.is_listened_to(), "nobody is heard before they agree");

    first.desk.student(StudentAction::TakeCall);
    teacher.until("both hear each other", || first.hears_teacher() && teacher.hears(STUDENTS));
    teacher.until("the desk shows it", || teacher.voices()[0] == VoiceState::Talking);
    assert!(teacher.voice().starts_with("Talking with LAB-01 · 0:0"), "{}", teacher.voice());
    teacher.until("both can be seen speaking", || {
        window.get_voice_own() > 0.5 && window.get_voice_theirs() > 0.5
    });

    teacher.click("Record the conversation");
    teacher.until("the student is told", || first.pc.scene().voice.unwrap().is_recorded);
    teacher.until("the bar says so", || teacher.voice().contains("Recorded for 0:01"));
    teacher.click("Stop recording the conversation");
    teacher.until("the student is told", || !first.pc.scene().voice.unwrap().is_recorded);
    teacher.click("Hang up");
    teacher.until("it is over", || first.call().is_none() && !first.pc.is_listened_to());
    teacher.until("the bar is gone", || !window.get_voice().on);
    assert_eq!(teacher.voices(), [VoiceState::None; 2]);
    assert_eq!(teacher.toast(), "", "the teacher knows that they hung up");

    // It is in the list, and both voices are heard again.
    teacher.shows_recordings();
    teacher.until("it is there", || teacher.listed() == ["LAB-01"]);
    let note = window.get_recordings().row_data(0).unwrap().note;
    assert!(note.ends_with(" · conversation"), "{note}");
    let quiet = || teacher.heard.lock().unwrap().is_none();
    *teacher.heard.lock().unwrap() = None;
    let player = teacher.watch(0);
    assert_eq!((player.get_state(), player.get_heading()), (PlayerState::Ready, "LAB-01".into()));
    assert!(player.get_voices() && player.get_length() > 0.9, "{}", player.get_length());
    for wave in [player.get_teacher_wave(), player.get_student_wave()] {
        assert!(wave.iter().any(|loud| loud > 0.5));
    }
    teacher.until("something is heard", || !quiet());
    teacher.until("it is over", || !player.get_playing());
    // A click into the voices goes there.
    let (x, y) = centre(&player, "How loud you and the student were");
    teacher.stage.on(&player).click(x, y);
    teacher.breathe();
    let share = player.get_position() / player.get_length();
    assert!((share - 0.5).abs() < 0.01, "{share}");

    let copy = teacher.folder.path().join("Copy.wav");
    teacher.save_as.replace(Some(copy.clone()));
    teacher.press_in(&player, "Save as WAV…");
    let text = format!("Saved {}", copy.display());
    teacher.until("the copy is saved", || player.get_toast() == text.as_str());
    assert_eq!(teacher.last_new_file.get(), Some(NewFile::Voices));
    assert!(Sound::open_path(&copy, &[]).unwrap().is_finished());
    let all = teacher.handle().recordings().unwrap();
    assert!(matches!(all.as_slice(), [only] if only.entry.what == RecordedAs::Voices));
    teacher.close();
}

#[test]
fn a_student_decides_whether_to_talk() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    let (first, second) = (&students[0], &students[1]);
    teacher.click("LAB-01");
    teacher.with_control_and_shift("j");
    teacher.until("it rings", || first.call() == Some(VoiceStage::Ringing));
    first.desk.student(StudentAction::EndCall);
    let declined = "LAB-01 doesn't want to talk right now";
    teacher.until("the teacher is told", || teacher.toast() == declined);
    assert!(!window.get_voice().on && teacher.voices() == [VoiceState::None; 2]);

    // A call that the teacher gives up leaves a note.
    teacher.with_control_and_shift("j");
    teacher.until("it rings", || first.call() == Some(VoiceStage::Ringing));
    teacher.with_control_and_shift("j");
    teacher.until("it is over", || first.call().is_none());
    teacher.until("there is a note", || {
        first.pc.news().iter().any(|news| news.deed == Deed::WantedToTalk)
    });

    // Either side can hang up.
    teacher.click("LAB-02");
    teacher.talk_with(second);
    second.desk.student(StudentAction::EndCall);
    teacher.until("the teacher is told", || teacher.toast() == "LAB-02 hung up");

    // A lock would keep the student from hanging up, so it ends the call.
    teacher.talk_with(second);
    teacher.with_control("l");
    let ended = "The call with LAB-02 ended, because their mouse and keyboard aren't free";
    teacher.until("the teacher is told", || teacher.toast() == ended);
    teacher.with_control_and_shift("j");
    teacher.until("it can't be done now", || {
        teacher.toast().starts_with("LAB-02 can't be called: the keyboard and mouse are locked")
    });
    teacher.close();
}

#[test]
fn a_call_can_begin_next_to_the_screen() {
    let (teacher, students) = Teacher::with_class(1);
    let look = teacher.look_at("LAB-01");
    let press = |name: &str| {
        let (x, y) = centre(&look, name);
        teacher.stage.on(&look).click(x, y);
        teacher.breathe();
    };
    press("Talk with this student");
    teacher.until("it rings", || students[0].call() == Some(VoiceStage::Ringing));
    assert!(look.get_on_call());
    students[0].desk.student(StudentAction::TakeCall);
    teacher.until("they talk", || students[0].hears_teacher());
    press("Hang up");
    teacher.until("it is over", || students[0].call().is_none() && !look.get_on_call());

    // Whoever has the student's mouse could accept in their place.
    press("Help with mouse and keyboard");
    teacher.until("the teacher has them", || students[0].watching().control.is_some());
    press("Talk with this student");
    let first = "Give the mouse and keyboard back first, so that the student can answer";
    assert_eq!(look.get_toast(), first);
    assert!(students[0].call().is_none());
    teacher.close();
}
