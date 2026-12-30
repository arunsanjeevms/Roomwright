//! Recordings from a made-up student PC, over a real connection and into real files.

mod common;

use std::path::Path;

use common::{Teacher, connected, eventually};
use rw_console::{
    ConsoleEvent, LinkState, RecordWhen, RecordWhom, Recorded, RecordedAs, RecordingFormat,
    RecordingSettings,
};
use rw_media::{H264Decoder, h264::probe};
use rw_proto::{PublicKey, Role};
use rw_record::{Film, FilmError, RecordingKey};
use rw_store::ActionLog;

fn often() -> RecordingSettings {
    RecordingSettings { interval_ms: 100, ..RecordingSettings::default() }
}

fn all(teacher: &Teacher) -> Vec<Recorded> {
    let mut all = teacher.handle.recordings().unwrap();
    all.reverse();
    all
}

fn has_begun(teacher: &Teacher, pc: PublicKey) -> bool {
    teacher.handle.recording_now().get(&pc).is_some_and(|now| now.since.is_some())
}

/// How many pictures the first recording has so far. It can be watched while it grows.
fn pictures(teacher: &Teacher) -> usize {
    let recorded = all(teacher);
    let film = recorded.first().and_then(|it| Film::open_path(&it.entry.path, &[]).ok());
    film.map_or(0, |film| film.pictures().len())
}

/// Waits until there are so many finished recordings.
async fn finished(teacher: &Teacher, count: usize) -> Vec<Recorded> {
    let done = || all(teacher).iter().filter(|it| it.entry.length.is_some()).count() >= count;
    eventually("the recording is finished", done).await;
    all(teacher)
}

/// Pictures, as many as there are, all of which can be shown.
fn watch(path: &Path, keys: &[RecordingKey]) -> usize {
    let mut film = Film::open_path(path, keys).unwrap();
    assert!(film.is_finished());
    let (width, height) = (film.header().width, film.header().height);
    let mut decoder = H264Decoder::new(width, height).unwrap();
    for index in 0..film.pictures().len() {
        let shown = decoder.decode(&film.read(index).unwrap()).unwrap();
        assert_eq!(shown.expect("a picture").size(), (width, height));
    }
    film.pictures().len()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_screen_is_recorded_until_the_teacher_stops_and_the_student_knows() {
    if !probe().encode || !probe().decode {
        return;
    }
    let (teacher, student, key) = connected(Role::Teacher).await;
    teacher.handle.set_recording(often()).unwrap();
    assert!(teacher.handle.recording_now().is_empty());
    teacher.handle.record(&[key], true);
    student.sees("that it is recorded", |w| w.recording == ["Ms Okonkwo"]).await;
    assert!(student.pc.watching().close_up.is_empty());
    eventually("there are some pictures", || pictures(&teacher) > 3).await;
    let now = teacher.handle.recording_now()[&key].clone();
    assert!(now.by_hand && now.problem.is_none());
    let running = &all(&teacher)[0];
    assert!(running.is_running);
    assert!(teacher.handle.delete_recording(running.id).is_err(), "it is still in use");

    teacher.handle.record(&[key], false);
    student.sees("that it is over", |w| w.recording.is_empty()).await;
    assert!(teacher.handle.recording_now().is_empty());
    let recorded = finished(&teacher, 1).await.remove(0);
    assert_eq!((recorded.entry.name.as_str(), recorded.is_running), ("LAB-01", false));
    assert_eq!(recorded.entry.user.as_deref(), Some("student1"));
    assert!(recorded.entry.path.starts_with(teacher.handle.recording_folder()));
    assert!(watch(&recorded.entry.path, &[]) > 3);

    teacher.handle.delete_recording(recorded.id).unwrap();
    assert!(!recorded.entry.path.exists() && all(&teacher).is_empty());
    assert!(!recorded.entry.path.parent().unwrap().exists(), "nor is an empty folder left");

    // Both sides have noted it.
    let folders = [teacher.folder, student.folder];
    student.node.stop().await;
    drop(teacher.handle);
    teacher.console.stop().await;
    for folder in &folders {
        let log = ActionLog::open(folder.path().join("actions.redb")).unwrap();
        let log = log.between(jiff::Timestamp::MIN, jiff::Timestamp::MAX, 100).unwrap();
        for action in ["look.record.start", "look.record.stop"] {
            assert!(log.iter().any(|logged| logged.record.action == action), "{action}: {log:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dropout_does_not_end_a_recording() {
    if !probe().encode || !probe().decode {
        return;
    }
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    teacher.handle.set_recording(often()).unwrap();
    teacher.handle.record(&[key], true);
    eventually("it has begun", || has_begun(&teacher, key)).await;
    teacher.reconnect(key).await;
    student.sees("that it goes on", |w| w.recording == ["Ms Okonkwo"]).await;
    let before = pictures(&teacher);
    eventually("it goes on", || pictures(&teacher) > before + 2).await;
    teacher.handle.record(&[key], false);
    assert_eq!(finished(&teacher, 1).await.len(), 1);
    assert!(watch(&all(&teacher)[0].entry.path, &[]) > 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_is_encrypted_opens_only_with_the_password() {
    if !probe().encode || !probe().decode {
        return;
    }
    let (teacher, _student, key) = connected(Role::Teacher).await;
    let secret = RecordingKey::new("blue whale 7").unwrap();
    teacher.handle.set_recording_keys(Some(secret.clone()), Vec::new());
    let settings = RecordingSettings { encrypt: true, format: RecordingFormat::Mkv, ..often() };
    teacher.handle.set_recording(settings).unwrap();
    teacher.handle.record(&[key], true);
    eventually("it has begun", || has_begun(&teacher, key)).await;
    // Closing the console finishes the file.
    let folder = teacher.folder;
    drop(teacher.handle);
    teacher.console.stop().await;
    let index = rw_store::RecordingIndex::open(folder.path().join("recordings.redb")).unwrap();
    let (_, entry) = index.all().unwrap().remove(0);
    assert!(entry.is_sealed && entry.length.is_some());
    assert!(entry.path.extension().is_some_and(|ending| ending == "rwrec"));
    assert!(matches!(Film::open_path(&entry.path, &[]), Err(FilmError::Locked(_))));
    assert!(watch(&entry.path, &[secret]) >= 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pcs_are_recorded_by_themselves_until_somebody_stops_that() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    let settings = RecordingSettings {
        format: RecordingFormat::Pictures,
        when: RecordWhen::Always,
        whom: RecordWhom::Pcs(vec![PublicKey([7; 32])]),
        ..often()
    };
    teacher.handle.set_recording(settings.clone()).unwrap();
    assert!(teacher.handle.recording_now().is_empty(), "it is another PC's turn");
    let everyone = RecordingSettings { whom: RecordWhom::Everyone, ..settings };
    teacher.handle.set_recording(everyone.clone()).unwrap();
    eventually("it has begun", || has_begun(&teacher, key)).await;
    assert!(!teacher.handle.recording_now()[&key].by_hand);

    teacher.handle.record(&[key], false);
    student.sees("that it is over", |w| w.recording.is_empty()).await;
    tokio::time::sleep(std::time::Duration::from_millis(2_500)).await;
    assert!(teacher.handle.recording_now().is_empty(), "it stays stopped");
    teacher.handle.record(&[key], true);
    student.sees("that it goes on", |w| !w.recording.is_empty()).await;
    eventually("it has begun again", || has_begun(&teacher, key)).await;

    // Other settings begin another recording at once.
    teacher.handle.set_recording(RecordingSettings { quality: 30, ..everyone }).unwrap();
    eventually("there are three", || all(&teacher).len() == 3).await;
    assert!(all(&teacher).iter().all(|recorded| recorded.entry.what == RecordedAs::Pictures));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whoever_may_only_look_records_nothing() {
    let (mut teacher, student, key) = connected(Role::Viewer).await;
    teacher.handle.record(&[key], true);
    let failed = |event: &ConsoleEvent| matches!(event, ConsoleEvent::Failed { action, .. } if *action == "look.record.start");
    teacher.wait_for("the refusal", failed).await;
    let now = teacher.handle.recording_now()[&key].clone();
    assert!(now.problem.unwrap().contains("Teacher role"));
    assert!(student.pc.watching().recording.is_empty() && all(&teacher).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pc_that_is_away_is_recorded_when_it_comes_back() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    let settings = RecordingSettings { format: RecordingFormat::Pictures, ..often() };
    teacher.handle.set_recording(settings).unwrap();
    let off = student.switch_off().await;
    teacher.wait_for_link(key, LinkState::Offline).await;
    teacher.handle.record(&[key], true);
    let now = teacher.handle.recording_now()[&key].clone();
    assert!(now.by_hand && now.since.is_none(), "it waits for the PC: {now:?}");
    let student = off.switch_on().await;
    student.sees("that it is recorded", |w| w.recording == ["Ms Okonkwo"]).await;
    eventually("it has begun", || has_begun(&teacher, key)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_recorded_openly_while_the_password_is_missing() {
    if !probe().encode || !probe().decode {
        return;
    }
    let (teacher, _student, key) = connected(Role::Teacher).await;
    teacher.handle.set_recording(RecordingSettings { encrypt: true, ..often() }).unwrap();
    // One that can only open older recordings doesn't count.
    let older = RecordingKey::new("red squirrel 6").unwrap();
    teacher.handle.set_recording_keys(None, vec![older]);
    assert!(!teacher.handle.has_recording_key());
    teacher.handle.record(&[key], true);
    let problem = || teacher.handle.recording_now()[&key].problem.clone();
    eventually("it says why not", || problem().is_some_and(|it| it.contains("password"))).await;
    assert!(all(&teacher).is_empty());

    let first = RecordingKey::new("blue whale 7").unwrap();
    teacher.handle.set_recording_keys(Some(first.clone()), Vec::new());
    eventually("it has begun", || has_begun(&teacher, key)).await;
    // From now on, only the new password opens what is recorded.
    let second = RecordingKey::new("green turtle 8").unwrap();
    teacher.handle.set_recording_keys(Some(second), vec![first]);
    eventually("another film has begun", || all(&teacher).len() == 2).await;
    eventually("with pictures", || has_begun(&teacher, key)).await;
    teacher.handle.record(&[key], false);
    let recorded = finished(&teacher, 2).await;
    for (recorded, password) in recorded.iter().zip(["blue whale 7", "green turtle 8"]) {
        assert!(recorded.entry.is_sealed);
        let Err(FilmError::Locked(lock)) = Film::open_path(&recorded.entry.path, &[]) else {
            panic!("{password}: it is open to everyone");
        };
        assert!(watch(&recorded.entry.path, &[lock.open(password).unwrap()]) > 0);
    }

    // A copy is for everyone, and that somebody made one is noted.
    let copy = teacher.folder.path().join("copy.mp4");
    assert!(teacher.handle.copy_recording(recorded[0].id, &copy, |_| true).unwrap());
    assert!(watch(&copy, &[]) > 0);
    teacher.handle.delete_recording(recorded[0].id).unwrap();
    assert!(teacher.handle.copy_recording(recorded[0].id, &copy, |_| true).is_err());
    let noted = |action: &str| {
        let log = teacher.handle.actions(jiff::Timestamp::MIN, jiff::Timestamp::MAX, 100);
        log.unwrap().iter().any(|it| it.record.action == action && it.record.target == "LAB-01")
    };
    eventually("both are noted", || noted("look.record.copy") && noted("look.record.delete")).await;
}
