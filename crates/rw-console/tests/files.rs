//! Files, from the console to the student PC and back.

mod common;

use std::{
    fs,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use common::{Student, Teacher, connected, eventually};
use jiff::Timestamp;
use rw_console::{
    Collection, ConsoleEvent, HandOut, LinkState, Outcome, Pickup, Progress, RequestError, Sorting,
    Transfer, TransferState,
};
use rw_proto::{
    PublicKey, Refusal, Role, ScreenState, TransferId,
    files::{Afterwards, FileProblem, FileStamp, Folder, FoundFile, IfThere, Location, PART_SIZE},
};
use rw_store::{is_from_internet, mark_from_internet};
use rw_student::{Deed, News, SPARE_ROOM};
use tempfile::TempDir;

fn documents(below: &str) -> Location {
    Location { folder: Folder::Documents, below: below.into() }
}

/// Contents in which every mistake shows.
fn noise(size: usize) -> Vec<u8> {
    (0..size as u32).map(|at| (at.wrapping_mul(2_654_435_761) >> 13) as u8).collect()
}

fn put(folder: &Path, name: &str, contents: impl AsRef<[u8]>) -> PathBuf {
    let path = folder.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, contents).unwrap();
    path
}

fn stamp(path: &Path) -> FileStamp {
    FileStamp::from(&fs::metadata(path).unwrap())
}

fn hand_out(items: &[&Path]) -> HandOut {
    let items = items.iter().map(|item| item.to_path_buf()).collect();
    HandOut { items, to: documents(""), if_there: IfThere::KeepBoth, then: Afterwards::Nothing }
}

fn transfer(teacher: &Teacher, id: TransferId) -> Transfer {
    teacher.handle.transfers().into_iter().find(|transfer| transfer.id == id).unwrap()
}

fn progress(teacher: &Teacher, id: TransferId) -> Progress {
    transfer(teacher, id).pcs.remove(0)
}

async fn finished(teacher: &Teacher, id: TransferId) -> Progress {
    let is_over = || transfer(teacher, id).pcs.iter().all(|pc| pc.state.is_over());
    eventually("the transfer is over", is_over).await;
    progress(teacher, id)
}

/// The latest thing in the teacher's log.
fn logged(teacher: &Teacher) -> (String, String, Outcome) {
    let last = teacher.handle.actions(Timestamp::MIN, Timestamp::MAX, 1).unwrap().remove(0).record;
    (last.action, last.detail, last.outcome)
}

fn problem(file: &str, reason: &str) -> FileProblem {
    FileProblem { file: file.into(), reason: reason.into() }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_and_folders_arrive_as_they_were() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    let home = TempDir::new().unwrap();
    let film = put(home.path(), "Film.mp4", noise(3 * PART_SIZE + 7));
    mark_from_internet(&film);
    let old = fs::OpenOptions::new().write(true).open(&film).unwrap();
    old.set_modified(std::time::SystemTime::now() - Duration::from_secs(90 * 24 * 3600)).unwrap();
    drop(old);
    let project = home.path().join("Project");
    put(&project, "Plan.docx", "where rain comes from");
    put(&project, r"Pictures\Map.png", noise(PART_SIZE));
    put(&project, "Empty.txt", "");
    fs::create_dir(project.join("Results")).unwrap();

    let wanted = HandOut {
        to: documents("Lesson 5"),
        then: Afterwards::ShowFolder,
        ..hand_out(&[&film, &project])
    };
    let id = teacher.handle.hand_out(wanted, &[key]);
    teacher.wait_for("news", |event| *event == ConsoleEvent::TransferChanged).await;
    let done = finished(&teacher, id).await;
    let bytes = (3 * PART_SIZE + 7 + PART_SIZE + 21) as u64;
    assert_eq!((done.state, done.files, done.of_files), (TransferState::Done, 4, 4));
    assert_eq!((done.bytes, done.of_bytes, done.can_retry), (bytes, bytes, false));
    let title = "Film.mp4 and 1 more, 4 files";
    assert_eq!(transfer(&teacher, id).title, title);

    let there = student.pc.files().path(&documents("Lesson 5"));
    for path in
        ["Film.mp4", r"Project\Plan.docx", r"Project\Pictures\Map.png", r"Project\Empty.txt"]
    {
        let (from, to) = (home.path().join(path), there.join(path));
        assert!(fs::read(&from).unwrap() == fs::read(&to).unwrap(), "{path}");
        assert_eq!(stamp(&from), stamp(&to), "{path}");
        assert_eq!(is_from_internet(&to), path == "Film.mp4", "{path}");
    }
    assert!(there.join(r"Project\Results").is_dir());

    let folder = r"Documents\Lesson 5".to_owned();
    let deed = Deed::Received { name: "Film.mp4".into(), count: 4, folder, opened: false };
    assert_eq!(student.pc.news(), [News { from: "Ms Okonkwo".into(), deed }]);
    assert_eq!(student.pc.files().opened(), [there]);
    let detail = format!(r"{title} (Documents\Lesson 5)");
    assert_eq!(logged(&teacher), ("files.send".into(), detail.clone(), Outcome::Done));
    let Student { node, folder, .. } = student;
    node.stop().await;
    let log = rw_store::ActionLog::open(folder.path().join("actions.redb")).unwrap();
    let mut all = log.between(Timestamp::MIN, Timestamp::MAX, 10).unwrap();
    assert_eq!(all.len(), 1);
    let ours = all.remove(0).record;
    assert_eq!((&*ours.action, ours.detail, ours.outcome), ("files.send", detail, Outcome::Done));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_is_there_already_is_treated_as_the_teacher_wishes() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    let home = TempDir::new().unwrap();
    let plan = put(home.path(), "Plan.docx", "new");
    let project = home.path().join("Project");
    put(&project, "Map.png", "new map");
    let files = student.pc.files();
    files.put(&documents(""), "Plan.docx", "old").unwrap();
    files.put(&documents("Project"), "Map.png", "old map").unwrap();
    let send = async |if_there| {
        let id =
            teacher.handle.hand_out(HandOut { if_there, ..hand_out(&[&plan, &project]) }, &[key]);
        let done = finished(&teacher, id).await;
        assert_eq!((done.state, done.problems), (TransferState::Done, vec![]));
        (done.files, done.kept)
    };
    let read = |path| fs::read_to_string(files.path(&documents("")).join(path)).unwrap();

    assert_eq!(send(IfThere::Leave).await, (0, 2));
    assert_eq!((read("Plan.docx"), read(r"Project\Map.png")), ("old".into(), "old map".into()));
    assert_eq!(student.pc.news(), [], "there was nothing to tell");

    assert_eq!(send(IfThere::KeepBoth).await, (2, 0));
    assert_eq!(
        files.list(&documents("")),
        ["Plan (2).docx", "Plan.docx", "Project", "Project (2)"]
    );
    assert_eq!(read(r"Project (2)\Map.png"), "new map");
    assert_eq!(files.list(&documents("Project")), ["Map.png"]);

    assert_eq!(send(IfThere::Replace).await, (2, 0));
    assert_eq!((read("Plan.docx"), read(r"Project\Map.png")), ("new".into(), "new map".into()));
    assert_eq!(files.recycled(), ["Map.png", "Plan.docx"]);
    assert_eq!(files.list(&documents("")).len(), 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_can_be_opened_when_it_arrives() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    let home = TempDir::new().unwrap();
    let (plan, setup) =
        (put(home.path(), "Plan.docx", "rain"), put(home.path(), "Setup.exe", "not really"));
    let send = async |items: &[&Path]| {
        let wanted = HandOut { then: Afterwards::OpenFile, ..hand_out(items) };
        let id = teacher.handle.hand_out(wanted, &[key]);
        finished(&teacher, id).await
    };
    let there = student.pc.files().path(&documents(""));
    assert_eq!(send(&[&plan]).await.state, TransferState::Done);
    assert_eq!(student.pc.files().opened(), [there.join("Plan.docx")]);
    let News { deed, .. } = student.pc.news().remove(0);
    assert!(matches!(deed, Deed::Received { opened: true, .. }), "{deed:?}");

    // Opening several at once would be a mess, so they are shown.
    assert_eq!(send(&[&plan, &setup]).await.state, TransferState::Done);
    assert_eq!(student.pc.files().opened().last(), Some(&there));

    // This would run it, which takes more than a teacher.
    let refused = send(&[&setup]).await;
    let TransferState::Failed(reason) = refused.state else { panic!("{refused:?}") };
    assert_eq!(reason, RequestError::Refused(Refusal::NeedsRole(Role::Admin)).to_string());
    assert_eq!(student.pc.files().list(&documents("")).len(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_a_dropout_it_goes_on_where_it_was() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    let home = TempDir::new().unwrap();
    let film = put(home.path(), "Film.mp4", noise(8 * PART_SIZE + 99));
    let last = put(home.path(), "Last.txt", "last");
    let speed = Some(4 * PART_SIZE as u64);
    teacher.handle.set_speed_limit(speed);
    let id = teacher.handle.hand_out(hand_out(&[&film, &last]), &[key]);
    let has = |least: usize| progress(&teacher, id).bytes >= (least * PART_SIZE) as u64;
    eventually("some of it has arrived", || has(2)).await;
    let before = progress(&teacher, id).bytes;
    teacher.reconnect(key).await;
    teacher.handle.set_speed_limit(None);
    let mut least = u64::MAX;
    loop {
        let now = progress(&teacher, id);
        if now.state.is_over() {
            break;
        }
        least = least.min(now.bytes);
        tokio::task::yield_now().await;
    }
    assert!(least >= before && before > 0, "{least} {before}");
    let done = progress(&teacher, id);
    assert_eq!((done.state, done.files, done.problems), (TransferState::Done, 2, vec![]));
    assert_eq!(student.pc.files().list(&documents("")), ["Film.mp4", "Last.txt"]);
    let there = student.pc.files().path(&documents("")).join("Film.mp4");
    assert!(fs::read(there).unwrap() == fs::read(film).unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn absent_pcs_get_their_files_later() {
    let (mut teacher, first, one) = connected(Role::Teacher).await;
    let second = Student::start(2, vec![teacher.enrolment(Role::Teacher).into()]).await;
    let two = second.node.public_key();
    teacher.handle.add_by_address(second.address()).await.unwrap();
    teacher.wait_for_link(two, LinkState::Online).await;
    // Nobody is signed in on the first PC, and the second one is off.
    first.pc.change_status(|status| status.screen = ScreenState::NoUser);
    teacher
        .wait_for("nobody is there", |event| {
            matches!(event, ConsoleEvent::Status { pc, status }
                if *pc == one && status.screen == ScreenState::NoUser)
        })
        .await;
    drop(second);
    teacher.wait_for_link(two, LinkState::Offline).await;

    let home = TempDir::new().unwrap();
    let plan = put(home.path(), "Plan.docx", "rain");
    let id = teacher.handle.hand_out(hand_out(&[&plan]), &[one, two]);
    let states = || {
        let pcs = transfer(&teacher, id).pcs;
        pcs.into_iter().map(|pc| pc.state).collect::<Vec<_>>()
    };
    eventually("both are away", || states() == [TransferState::Away, TransferState::Away]).await;
    first.pc.change_status(|status| status.screen = ScreenState::default());
    eventually("the first one has it", || states()[0] == TransferState::Done).await;
    assert_eq!(first.pc.files().list(&documents("")), ["Plan.docx"]);
    assert_eq!(states()[1], TransferState::Away);
    // There is no point in waiting for ever.
    teacher.handle.stop_transfer(id, &[two]);
    assert_eq!(states()[1], TransferState::Stopped);
    let stopped = Outcome::Refused("stopped after 0 of 1 files".into());
    assert_eq!(logged(&teacher), ("files.send".into(), "Plan.docx (Documents)".into(), stopped));
    teacher.handle.clear_transfers();
    assert_eq!(teacher.handle.transfers(), []);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_transfer_can_be_stopped_and_go_on() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    let home = TempDir::new().unwrap();
    let (first, film) = (
        put(home.path(), "First.txt", "first"),
        put(home.path(), "Film.mp4", noise(6 * PART_SIZE)),
    );
    teacher.handle.set_speed_limit(Some(2 * PART_SIZE as u64));
    let id = teacher.handle.hand_out(hand_out(&[&first, &film]), &[key]);
    eventually("it has begun", || progress(&teacher, id).bytes > PART_SIZE as u64).await;
    teacher.handle.stop_transfer(id, &[key]);
    let stopped = progress(&teacher, id);
    assert_eq!((&stopped.state, stopped.can_retry), (&TransferState::Stopped, true));
    eventually("the student is told", || !student.pc.news().is_empty()).await;
    let folder = "Documents".to_owned();
    let deed = Deed::Received { name: "First.txt".into(), count: 1, folder, opened: false };
    assert_eq!(student.pc.news()[0].deed, deed);
    assert_eq!(student.pc.files().list(&documents("")), ["First.txt"]);
    let outcome = Outcome::Refused("stopped after 1 of 2 files".into());
    assert_eq!(logged(&teacher).2, outcome);

    teacher.handle.set_speed_limit(None);
    teacher.handle.retry_transfer(id, &[key]);
    let done = finished(&teacher, id).await;
    assert_eq!((done.state, done.files, done.bytes), (TransferState::Done, 2, done.of_bytes));
    assert_eq!(student.pc.files().list(&documents("")), ["Film.mp4", "First.txt"]);
    // It's over, so neither of these has an effect.
    teacher.handle.stop_transfer(id, &[key]);
    teacher.handle.retry_transfer(id, &[key]);
    assert_eq!(progress(&teacher, id).state, TransferState::Done);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_bad_file_does_not_stop_the_others() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    let home = TempDir::new().unwrap();
    let (plan, map) = (put(home.path(), "Plan.docx", "new"), put(home.path(), "Map.png", "map"));
    let old = student.pc.files().put(&documents(""), "Plan.docx", "old").unwrap();
    let open = fs::OpenOptions::new().read(true).share_mode(1).open(&old).unwrap();
    let wanted = HandOut { if_there: IfThere::Replace, ..hand_out(&[&plan, &map]) };
    let id = teacher.handle.hand_out(wanted, &[key]);
    let done = finished(&teacher, id).await;
    let reason = "Plan.docx is open in a program here";
    assert_eq!((done.state, done.files, done.can_retry), (TransferState::Done, 1, true));
    assert_eq!(done.problems, [problem("Plan.docx", reason)]);
    assert_eq!(done.bytes, done.of_bytes);
    let outcome = Outcome::Refused(format!("1 of 2 files arrived. Plan.docx: {reason}"));
    assert_eq!(logged(&teacher).2, outcome);
    assert_eq!(fs::read(&old).unwrap(), b"old");

    drop(open);
    teacher.handle.retry_transfer(id, &[key]);
    let done = finished(&teacher, id).await;
    assert_eq!((done.state, done.files, done.problems), (TransferState::Done, 2, vec![]));
    assert_eq!(fs::read(&old).unwrap(), b"new");
    assert_eq!(student.pc.files().recycled(), ["Plan.docx"]);
    assert_eq!(student.pc.files().list(&documents("")), ["Map.png", "Plan.docx"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pc_without_room_says_so_before_anything_is_sent() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    let home = TempDir::new().unwrap();
    let film = put(home.path(), "Film.mp4", noise(2 * PART_SIZE));
    student.pc.files().set_room(SPARE_ROOM + (300 << 10));
    let id = teacher.handle.hand_out(hand_out(&[&film]), &[key]);
    let failed = finished(&teacher, id).await;
    let reason = "this needs 512 KB, and there is only room for 300 KB here".to_owned();
    assert_eq!((failed.state, failed.can_retry), (TransferState::Failed(reason), true));
    student.pc.files().set_room(1 << 30);
    teacher.handle.retry_transfer(id, &[key]);
    assert_eq!(finished(&teacher, id).await.state, TransferState::Done);

    // What isn't here any more can't be sent either, and nobody has to be asked.
    let missing = home.path().join("Missing.docx");
    let id = teacher.handle.hand_out(hand_out(&[&missing]), &[key]);
    let reason = "it can't be found on your PC".to_owned();
    assert_eq!(finished(&teacher, id).await.state, TransferState::Failed(reason));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_that_changes_on_the_way_is_not_sent_half_and_half() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    let home = TempDir::new().unwrap();
    let film = put(home.path(), "Film.mp4", noise(8 * PART_SIZE));
    teacher.handle.set_speed_limit(Some(8 * PART_SIZE as u64));
    let id = teacher.handle.hand_out(hand_out(&[&film]), &[key]);
    eventually("it has begun", || progress(&teacher, id).bytes > 0).await;
    fs::write(&film, noise(9 * PART_SIZE)).unwrap();
    teacher.handle.set_speed_limit(None);
    let reason = "it has changed on your PC since you handed it out".to_owned();
    assert_eq!(finished(&teacher, id).await.state, TransferState::Failed(reason));
    assert_eq!(student.pc.files().list(&documents("")).len(), 0);
}

async fn find(teacher: &Teacher, key: PublicKey, names: &[&str]) -> (Vec<FoundFile>, String) {
    let (names, mut files) = (names.iter().map(|&name| name.to_owned()).collect(), Vec::new());
    let found = |some: Vec<FoundFile>| files.extend(some);
    let end = teacher.handle.find_files(&key, documents(""), names, true, found).await.unwrap();
    assert_eq!((end.left_out, end.is_cut), (0, false));
    files.sort_by(|one, other| one.path.cmp(&other.path));
    (files, end.user)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn work_is_collected_and_sorted_by_student() {
    let (mut teacher, first, one) = connected(Role::Teacher).await;
    let second = Student::start(2, vec![teacher.enrolment(Role::Teacher).into()]).await;
    let two = second.node.public_key();
    teacher.handle.add_by_address(second.address()).await.unwrap();
    teacher.wait_for_link(two, LinkState::Online).await;
    for (student, contents) in [(&first, noise(2 * PART_SIZE + 5)), (&second, b"rain".to_vec())] {
        let files = student.pc.files();
        files.put(&documents(r"Homework\Rain"), "Plan.docx", contents).unwrap();
        files.put(&documents(""), "Plan.docx", "a draft").unwrap();
        files.put(&documents(""), "Empty.docx", "").unwrap();
        files.put(&documents(""), "Secret diary.txt", "no").unwrap();
    }
    let mut pickups = Vec::new();
    for pc in [one, two] {
        let (files, user) = find(&teacher, pc, &["*.docx"]).await;
        assert_eq!(files.len(), 3);
        // Two students have the same name.
        pickups.push(Pickup { pc, label: "Amira".into(), user, files });
    }
    assert_eq!(pickups[1].user, "student2");

    let home = TempDir::new().unwrap();
    let into = home.path().join("Collected");
    let collect = async |sorting| {
        let (from, into, pickups) = (documents(""), into.clone(), pickups.clone());
        let id = teacher.handle.collect(Collection { from, pickups, into, sorting });
        let done = finished(&teacher, id).await;
        assert_eq!((done.state, done.files, done.problems), (TransferState::Done, 3, vec![]));
        assert_eq!(done.bytes, done.of_bytes);
        transfer(&teacher, id)
    };
    let transfer = collect(Sorting::Folders).await;
    assert_eq!((&*transfer.title, transfer.folder), ("Empty.docx and 5 more", Some(into.clone())));
    for (student, folder) in [(&first, "Amira"), (&second, "Amira (2)")] {
        for path in ["Empty.docx", "Plan.docx", r"Homework\Rain\Plan.docx"] {
            let from = student.pc.files().path(&documents("")).join(path);
            let to = into.join(folder).join(path);
            assert!(fs::read(&from).unwrap() == fs::read(&to).unwrap(), "{to:?}");
            assert_eq!(stamp(&from), stamp(&to), "{to:?}");
            assert!(is_from_internet(&to), "{to:?}");
        }
        assert_eq!(fs::read_dir(into.join(folder)).unwrap().count(), 3);
    }
    collect(Sorting::Together).await;
    let mut names: Vec<_> =
        fs::read_dir(&into).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "Amira",
            "Amira (2)",
            "Amira (2) - Empty.docx",
            "Amira (2) - Plan (2).docx",
            "Amira (2) - Plan.docx",
            "Amira - Empty.docx",
            "Amira - Plan (2).docx",
            "Amira - Plan.docx",
        ]
    );

    let folder = "Documents".to_owned();
    let deed = Deed::Collected { name: "Empty.docx".into(), count: 3, folder: folder.clone() };
    let looked = Deed::LookedFor { what: "*.docx".into(), folder };
    let deeds: Vec<_> = first.pc.news().into_iter().map(|news| news.deed).collect();
    assert_eq!(deeds, [looked, deed.clone(), deed]);
    let detail = "Empty.docx and 2 more (Documents)".to_owned();
    assert_eq!(logged(&teacher), ("files.collect".into(), detail, Outcome::Done));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn collecting_survives_a_dropout_and_a_student_who_goes_on_working() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    let files = student.pc.files();
    let film = files.put(&documents(""), "Film.mp4", noise(8 * PART_SIZE + 99)).unwrap();
    let last = files.put(&documents(""), "Last.txt", "a first version").unwrap();
    let (found, user) = find(&teacher, key, &[]).await;
    let home = TempDir::new().unwrap();
    let pickup = Pickup { pc: key, label: "Amira".into(), user, files: found };
    let (from, into, sorting) = (documents(""), home.path().to_owned(), Sorting::Together);
    teacher.handle.set_speed_limit(Some(4 * PART_SIZE as u64));
    let id = teacher.handle.collect(Collection { from, pickups: vec![pickup], into, sorting });
    let has = |least: usize| progress(&teacher, id).bytes >= (least * PART_SIZE) as u64;
    eventually("some of it is here", || has(2)).await;
    fs::write(&last, "a second and longer version").unwrap();
    let before = progress(&teacher, id).bytes;
    assert!(before > 0);
    teacher.reconnect(key).await;
    teacher.handle.set_speed_limit(None);
    let mut least = u64::MAX;
    loop {
        let now = progress(&teacher, id);
        if now.state.is_over() || now.files > 0 {
            break;
        }
        least = least.min(now.bytes);
        tokio::task::yield_now().await;
    }
    assert!(least >= before, "{least} {before}");
    let done = finished(&teacher, id).await;
    assert_eq!((done.state, done.files, done.problems), (TransferState::Done, 2, vec![]));
    let here = |name: &str| fs::read(home.path().join(name)).unwrap();
    assert!(here("Amira - Film.mp4") == fs::read(&film).unwrap());
    assert_eq!(here("Amira - Last.txt"), b"a second and longer version");
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 2);

    // One that is gone meanwhile doesn't stop the others.
    let (found, user) = find(&teacher, key, &[]).await;
    fs::remove_file(film).unwrap();
    let pickup = Pickup { pc: key, label: "Ben".into(), user, files: found };
    let (from, into) = (documents(""), home.path().to_owned());
    let id = teacher.handle.collect(Collection { from, pickups: vec![pickup], into, sorting });
    let done = finished(&teacher, id).await;
    assert_eq!((done.state, done.files, done.can_retry), (TransferState::Done, 1, true));
    assert_eq!(done.problems, [problem("Film.mp4", "Film.mp4 can't be found here")]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stopping_a_collection_leaves_no_half_files() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    student.pc.files().put(&documents(""), "Film.mp4", noise(8 * PART_SIZE)).unwrap();
    let (files, user) = find(&teacher, key, &["film"]).await;
    let home = TempDir::new().unwrap();
    let pickups = vec![Pickup { pc: key, label: "Amira".into(), user, files }];
    let (from, into, sorting) = (documents(""), home.path().to_owned(), Sorting::Together);
    teacher.handle.set_speed_limit(Some(2 * PART_SIZE as u64));
    let id = teacher.handle.collect(Collection { from, pickups, into, sorting });
    let count = || fs::read_dir(home.path()).unwrap().count();
    eventually("it has begun", || count() == 1).await;
    teacher.handle.stop_transfer(id, &[key]);
    eventually("nothing is left", || count() == 0).await;
    teacher.handle.set_speed_limit(None);
    teacher.handle.retry_transfer(id, &[key]);
    assert_eq!(finished(&teacher, id).await.state, TransferState::Done);
    assert_eq!(count(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_administrators_delete_files() {
    for role in [Role::Teacher, Role::Admin] {
        let (teacher, student, key) = connected(role).await;
        assert_eq!(teacher.handle.role(&key), Some(role));
        student.pc.files().put(&documents("Games"), "Star Hopper.zip", "game").unwrap();
        let (found, user) = find(&teacher, key, &["hopper"]).await;
        let files = [found[0].path.clone(), "Missing.zip".to_owned()];
        let result = teacher.handle.delete_files(&key, &user, documents(""), &files).await;
        let left = student.pc.files().list(&documents("Games"));
        let detail = r"Games\Star Hopper.zip and 1 more (Documents)".to_owned();
        if role == Role::Teacher {
            let refused = result.unwrap_err();
            assert_eq!(refused, RequestError::Refused(Refusal::NeedsRole(Role::Admin)));
            assert_eq!(left.len(), 1);
            let outcome = Outcome::Refused(refused.to_string());
            assert_eq!(logged(&teacher), ("files.delete".into(), detail, outcome));
            continue;
        }
        let problems = vec![problem("Missing.zip", "Missing.zip can't be found here")];
        assert_eq!((result, left.len()), (Ok((1, problems)), 0));
        assert_eq!(student.pc.files().recycled(), ["Star Hopper.zip"]);
        assert_eq!(logged(&teacher), ("files.delete".into(), detail, Outcome::Done));
        let deed = student.pc.news().pop().unwrap().deed;
        assert!(matches!(deed, Deed::Deleted { count: 1, .. }), "{deed:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn closing_the_console_ends_what_is_under_way() {
    let (teacher, _student, key) = connected(Role::Teacher).await;
    let home = TempDir::new().unwrap();
    let film = put(home.path(), "Film.mp4", noise(8 * PART_SIZE));
    teacher.handle.set_speed_limit(Some(1));
    let id = teacher.handle.hand_out(hand_out(&[&film]), &[key, PublicKey([9; 32])]);
    eventually("it has begun", || progress(&teacher, id).state == TransferState::Running).await;
    let Teacher { console, handle, .. } = teacher;
    // Whoever holds one of these keeps the console alive.
    drop(handle);
    let began = Instant::now();
    console.stop().await;
    assert!(began.elapsed() < Duration::from_secs(4), "a transfer keeps the console alive");
}
