//! Sends recordings to a made-up storage on this PC.

mod common;

use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use common::{Teacher, eventually};
use jiff::{Timestamp, ToSpan, tz::TimeZone};
use rw_cloud::PretendServer;
use rw_console::{
    ConsoleSettings, RecordedAs, RecordingEntry, RecordingSettings, Secret, SendState,
    SendingSettings, StorageKind, StorageSettings,
};
use rw_link::Identity;
use rw_store::{RecordingIndex, SettingsFile};
use tempfile::TempDir;

const SECRET: &str = "blue/whale+7";
const FOLDER: &str = "/hill-school/Room%2012";

/// The folder of a console that has made recordings before.
struct Shelf {
    folder: TempDir,
    index: RecordingIndex,
}

impl Shelf {
    fn new() -> Self {
        let folder = TempDir::new().unwrap();
        SettingsFile::new(folder.path().join("console.toml"))
            .save(&ConsoleSettings { display_name: "Ms Hill".into(), ..ConsoleSettings::default() })
            .unwrap();
        let index = RecordingIndex::open(folder.path().join("recordings.redb")).unwrap();
        Self { folder, index }
    }

    /// Adds a recording that was made so many hours ago, and returns its number.
    fn add(&self, name: &str, hours_ago: i64, what: RecordedAs, count: usize) -> (u64, PathBuf) {
        let began = Timestamp::now().checked_sub(hours_ago.hours()).unwrap();
        let day = began.to_zoned_datetime(TimeZone::UTC).strftime("%Y-%m-%d").to_string();
        let day = self.folder.path().join("Recordings").join(day);
        fs::create_dir_all(&day).unwrap();
        let path = day.join(name);
        let mut bytes = 0;
        if what == RecordedAs::Pictures {
            fs::create_dir(&path).unwrap();
            for number in 0..count {
                let name =
                    rw_record::picture_name(number, (10, (number / 60) as i8, (number % 60) as i8));
                fs::write(path.join(name), number.to_string()).unwrap();
                bytes += number.to_string().len() as u64;
            }
        } else {
            fs::write(&path, vec![count as u8; count]).unwrap();
            bytes = count as u64;
        }
        let entry = RecordingEntry {
            pc: [7; 32],
            name: name.into(),
            user: None,
            path: path.clone(),
            what,
            is_sealed: false,
            began: began.as_millisecond(),
            length: Some(1000),
            bytes,
        };
        (self.index.add(&entry).unwrap(), path)
    }

    async fn open(self) -> Teacher {
        let Self { folder, index } = self;
        drop(index);
        Teacher::resume(folder, Identity::generate().unwrap(), None).await
    }
}

fn server() -> PretendServer {
    let server = PretendServer::start();
    server.check_signatures("KEY1", &Secret::new(SECRET), "eu-west-2");
    server
}

/// Everything from the last `hours` is sent.
fn to(server: &PretendServer, hours: i64) -> SendingSettings {
    SendingSettings {
        since: Some(Timestamp::now().checked_sub(hours.hours()).unwrap()),
        storage: StorageSettings {
            kind: Some(StorageKind::S3),
            address: server.address(""),
            region: "eu-west-2".into(),
            bucket: "hill-school".into(),
            user: "KEY1".into(),
            folder: "Room 12".into(),
            ..StorageSettings::default()
        },
    }
}

fn is_sent(teacher: &Teacher, id: u64) -> bool {
    matches!(teacher.handle.sending().states.get(&id), Some(SendState::Sent { .. }))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recordings_arrive_and_are_not_sent_twice() {
    let shelf = Shelf::new();
    let (old, _) = shelf.add("Old.mp4", 30, RecordedAs::Film, 10);
    let (film, path) = shelf.add("Léa 10.15.03.mp4", 2, RecordedAs::Film, 5000);
    let (pictures, folder) = shelf.add("Tom 10.20.00", 1, RecordedAs::Pictures, 120);
    let (server, teacher) = (server(), shelf.open().await);
    assert!(!teacher.handle.sending().is_on && teacher.handle.sending().states.is_empty());
    let kept = teacher.handle.set_sending(to(&server, 5), Some(Secret::new(SECRET))).unwrap();
    eventually("both have arrived", || is_sent(&teacher, film) && is_sent(&teacher, pictures))
        .await;
    let sending = teacher.handle.sending();
    assert!(sending.is_on && sending.problem.is_none() && sending.waiting() == 0);
    assert_eq!(sending.states.get(&old), None);

    let day = path.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned();
    let film_there = format!("{FOLDER}/{day}/L%C3%A9a%2010.15.03.mp4");
    assert_eq!(server.file(&film_there), Some(vec![136; 5000]));
    let names = server.names();
    assert_eq!(names.len(), 121);
    assert_eq!(names.iter().filter(|name| name.contains("/Tom%2010.20.00/")).count(), 120);
    let log = teacher.handle.actions(Timestamp::MIN, Timestamp::MAX, 9).unwrap();
    assert_eq!(log.iter().filter(|it| it.record.action == "look.record.send").count(), 2);

    // An old one goes too if somebody chooses it.
    teacher.handle.send_recordings(&[old, film]).unwrap();
    eventually("the old one has arrived", || is_sent(&teacher, old)).await;
    let count = server.heard().len();

    // After a restart, it still knows what is there.
    let Teacher { console, handle, folder: home, .. } = teacher;
    drop(handle);
    console.stop().await;
    let teacher = Teacher::resume(home, Identity::generate().unwrap(), None).await;
    teacher.handle.set_sending_secret(kept);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(is_sent(&teacher, film) && is_sent(&teacher, old));
    assert_eq!(server.heard().len(), count);
    // A recording that is deleted here stays there.
    teacher.handle.delete_recording(pictures).unwrap();
    assert!(!folder.exists() && !teacher.handle.sending().states.contains_key(&pictures));
    assert_eq!(server.names().len(), 122);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_what_is_chosen_goes_if_that_is_wanted() {
    let shelf = Shelf::new();
    let (chosen, _) = shelf.add("Léa.mp4", 2, RecordedAs::Film, 50);
    let (other, _) = shelf.add("Tom.mp4", 1, RecordedAs::Film, 50);
    let (server, teacher) = (server(), shelf.open().await);
    let by_hand = || SendingSettings { since: None, ..to(&server, 0) };
    teacher.handle.set_sending(by_hand(), Some(Secret::new(SECRET))).unwrap();
    let sending = teacher.handle.sending();
    assert!(sending.is_on && sending.waiting() == 0);
    teacher.handle.send_recordings(&[chosen]).unwrap();
    eventually("the chosen one has arrived", || is_sent(&teacher, chosen)).await;
    assert_eq!(teacher.handle.sending().states.get(&other), None);

    // Whoever switches it off doesn't want to hear of the rest again.
    server.refuse(503);
    teacher.handle.send_recordings(&[other]).unwrap();
    assert_eq!(teacher.handle.sending().waiting(), 1);
    teacher.handle.set_sending(SendingSettings::default(), None).unwrap();
    assert!(!teacher.handle.sending().is_on);
    server.accept();
    teacher.handle.set_sending(by_hand(), Some(Secret::new(SECRET))).unwrap();
    let sending = teacher.handle.sending();
    assert!(is_sent(&teacher, chosen) && sending.waiting() == 0);
    teacher.handle.send_recordings(&[chosen]).unwrap();
    assert_eq!((teacher.handle.sending().waiting(), server.names().len()), (0, 1));

    // Another storage may have what the first one has.
    let mut another = by_hand();
    another.storage.bucket = "archive".into();
    teacher.handle.set_sending(another, Some(Secret::new(SECRET))).unwrap();
    teacher.handle.send_recordings(&[chosen]).unwrap();
    eventually("it is there as well", || {
        let states = teacher.handle.sending().states;
        matches!(states.get(&chosen), Some(SendState::Sent { place, .. }) if place == "archive")
    })
    .await;
    assert_eq!(server.names().len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_problem_is_told_and_new_settings_solve_it() {
    let shelf = Shelf::new();
    let (film, _) = shelf.add("Léa.mp4", 1, RecordedAs::Film, 50);
    let (server, teacher) = (server(), shelf.open().await);
    teacher.handle.set_sending(to(&server, 5), None).unwrap();
    let problem = || teacher.handle.sending().problem;
    eventually("there is a problem", || problem().is_some()).await;
    assert_eq!(problem().unwrap(), "The password or secret key is missing.");

    teacher.handle.set_sending(to(&server, 5), Some(Secret::new("another"))).unwrap();
    let is_refused = |problem: String| problem.contains("doesn't accept the key");
    eventually("it is refused", || problem().is_some_and(is_refused)).await;
    let sending = teacher.handle.sending();
    assert!(sending.again.is_some() && sending.waiting() == 1);
    let tried = teacher.handle.try_storage(&to(&server, 5).storage, None).await;
    assert!(is_refused(tried.unwrap_err()));
    let right = Some(Secret::new(SECRET));
    teacher.handle.try_storage(&to(&server, 5).storage, right.clone()).await.unwrap();
    assert!(server.names().is_empty());

    teacher.handle.set_sending(to(&server, 5), right).unwrap();
    eventually("it has arrived", || is_sent(&teacher, film)).await;
    assert_eq!(problem(), None);
    // The secret isn't for another account, so it doesn't go there either.
    let mut other = to(&server, 5);
    assert!(teacher.handle.has_sending_secret(&other.storage));
    other.storage.user = "KEY2".into();
    assert!(!teacher.handle.has_sending_secret(&other.storage));
    let kept = teacher.handle.set_sending(other, None).unwrap();
    assert!(kept.secret.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_deleted_because_of_its_age_before_it_is_sent() {
    let shelf = Shelf::new();
    let (film, path) = shelf.add("Old.mp4", 100, RecordedAs::Film, 50);
    let (server, teacher) = (server(), shelf.open().await);
    server.refuse(503);
    teacher.handle.set_sending(to(&server, 200), Some(Secret::new(SECRET))).unwrap();
    let clean = || {
        let settings = RecordingSettings { keep_days: Some(1), ..RecordingSettings::default() };
        teacher.handle.set_recording(settings).unwrap();
    };
    clean();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(path.exists(), "it isn't there yet");
    server.accept();
    // Without this, it would wait for a while.
    eventually("it has arrived", || {
        teacher.handle.send_again();
        is_sent(&teacher, film)
    })
    .await;
    clean();
    eventually("it is gone here", || !path.exists()).await;
    assert_eq!(server.names().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_cannot_be_sent_does_not_stop_the_others() {
    let shelf = Shelf::new();
    let (gone, path) = shelf.add("Gone.mp4", 3, RecordedAs::Film, 50);
    let (bad, _) = shelf.add("Bad.mp4", 2, RecordedAs::Film, 60);
    let (good, _) = shelf.add("Good.mp4", 1, RecordedAs::Film, 70);
    fs::remove_file(&path).unwrap();
    let (server, teacher) = (server(), shelf.open().await);
    // The first one that gets that far is too large.
    server.refuse_times(413, 1);
    teacher.handle.set_sending(to(&server, 5), Some(Secret::new(SECRET))).unwrap();
    eventually("the good one has arrived", || is_sent(&teacher, good)).await;
    let sending = teacher.handle.sending();
    assert_eq!(sending.states.get(&gone), None);
    assert_eq!(sending.states.get(&bad), Some(&SendState::Waiting));
    teacher.handle.send_again();
    eventually("the bad one has arrived as well", || is_sent(&teacher, bad)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_does_not_wait_for_a_slow_line() {
    let shelf = Shelf::new();
    let (film, _) = shelf.add("Long.mp4", 1, RecordedAs::Film, 3_000_000);
    let (server, teacher) = (server(), shelf.open().await);
    let mut slow = to(&server, 5);
    slow.storage.fastest = Some(100);
    teacher.handle.set_sending(slow, Some(Secret::new(SECRET))).unwrap();
    eventually("some of it is on its way", || {
        let states = teacher.handle.sending().states;
        matches!(states.get(&film), Some(SendState::Going { sent: 1.., of: 3_000_000 }))
    })
    .await;
    let start = Instant::now();
    drop(teacher.handle);
    teacher.console.stop().await;
    // All of it would take half a minute.
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    assert!(server.names().is_empty());
}
