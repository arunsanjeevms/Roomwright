//! Several consoles that share one history, in a made-up database on this PC.

mod common;

use common::{Teacher, eventually};
use jiff::Timestamp;
use rw_cloud::PretendDatabase;
use rw_console::{
    CollectedNote, HistorySettings, HistoryState, KnownPc, Outcome, Rights, Secret, SharedPc,
};
use rw_link::Identity;
use rw_proto::{PublicKey, UsageNote, UsagePage, Used};
use rw_store::UsageHistory;
use tempfile::TempDir;
use tokio::time::{Duration, sleep, timeout};

const MINUTE: i64 = 60_000;

fn password() -> Secret {
    Secret::new("blue whale")
}

fn at(database: &PretendDatabase) -> HistorySettings {
    HistorySettings { is_on: true, database: database.settings(), ..HistorySettings::default() }
}

fn note(user: &str, began: i64) -> UsageNote {
    let used = Used::Pc { arrived: false, active: 1 };
    UsageNote { user: user.into(), began, ended: began + 5 * MINUTE, used }
}

/// Has notes of this PC in the folder, before a console opens it.
fn write_notes(folder: &TempDir, pc: PublicKey, users: &[&str]) {
    let history = UsageHistory::open(folder.path().join("history.redb")).unwrap();
    let start = Timestamp::now().as_millisecond() - 60 * MINUTE;
    let notes = users.iter().zip(0..).map(|(user, index)| note(user, start + index * MINUTE));
    let (until, last) = history.read_until(&pc).unwrap();
    let page = UsagePage {
        log: until.max(1),
        last: last + users.len() as u64,
        notes: notes.collect(),
        has_more: false,
    };
    history.add(&pc, &page).unwrap();
}

/// A console that knows this PC and has notes of it.
async fn console(pc: u8, name: &str, users: &[&str]) -> Teacher {
    console_as(Identity::generate().unwrap(), pc, name, users).await
}

async fn console_as(identity: Identity, pc: u8, name: &str, users: &[&str]) -> Teacher {
    let (folder, key) = (tempfile::tempdir().unwrap(), PublicKey([pc; 32]));
    write_notes(&folder, key, users);
    let teacher = Teacher::resume(folder, identity, None).await;
    let known = KnownPc {
        key,
        name: format!("LAB-0{pc}"),
        nickname: Some(name.into()),
        address: None,
        group: vec!["Year 8".into()],
        place: None,
        cards: Vec::new(),
        server: None,
    };
    teacher.handle.change_settings(|all| all.pcs.push(known)).unwrap();
    teacher
}

fn share(teacher: &Teacher, database: &PretendDatabase) {
    teacher.handle.set_history(at(database), Some(password())).unwrap();
}

/// Waits for something and has the console look again and again, as it does by itself every
/// half a minute.
async fn soon(teacher: &Teacher, what: &str, check: impl Fn() -> bool) {
    let nudge = || {
        teacher.handle.share_history_now();
        check()
    };
    eventually(what, nudge).await;
}

async fn all_there(teacher: &Teacher) -> HistoryState {
    let handle = &teacher.handle;
    let is_done = || {
        let state = handle.history();
        state.waiting == 0 && state.arrived.is_some() && state.problem.is_none()
    };
    soon(teacher, "everything is there", is_done).await;
    handle.history()
}

async fn users(teacher: &Teacher) -> (Vec<String>, Vec<SharedPc>) {
    let begin = |pcs| (Vec::new(), pcs);
    let take = |(users, _): &mut (Vec<String>, _), CollectedNote { note, .. }| {
        users.push(note.user);
    };
    let read = teacher.handle.read_shared_usage(0..i64::MAX, begin, take);
    let (mut users, pcs) = read.await.unwrap();
    users.sort();
    (users, pcs)
}

/// Waits until exactly these users can be found in what the consoles share.
async fn until_there(teacher: &Teacher, wanted: &[&str]) {
    let look = async {
        while users(teacher).await.0 != wanted {
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(20), look).await.expect("they are there in time");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn everything_goes_there_and_comes_back() {
    let database = PretendDatabase::start(&password());
    let teacher = console(1, "Amira Khan", &["amira", "ben"]).await;
    teacher.handle.note("teacher.add", "Mr Diaz", "");
    share(&teacher, &database);
    eventually("the notes are there", || database.notes() == 2).await;
    // What a teacher has written stays here.
    teacher.handle.note("talk.message", "Everyone", "a surprise test on Friday");
    let state = all_there(&teacher).await;
    assert_eq!(state.rights, Some(Rights { write: true, read: true, delete: true }));
    let name = teacher.handle.settings().display_name;
    let added = [&name, "teacher.add", "Mr Diaz"].map(str::to_owned);
    let sent = [&name, "talk.message", "Everyone"].map(str::to_owned);
    let is_there = || database.actions() == [added.clone(), sent.clone()];
    soon(&teacher, "both actions are there", is_there).await;

    let (notes, pcs) = users(&teacher).await;
    assert_eq!(notes, ["amira", "ben"]);
    let amira = SharedPc {
        pc: PublicKey([1; 32]),
        name: "LAB-01".into(),
        desk: "Amira Khan".into(),
        room: "Year 8".into(),
    };
    assert_eq!(pcs, [amira]);
    let actions = teacher.handle.read_shared_actions(0..i64::MAX, 9).await.unwrap();
    let latest = &actions[0].record;
    assert_eq!((latest.action.as_str(), latest.detail.as_str()), ("talk.message", ""));
    assert_eq!(latest.outcome, Outcome::Done);

    // A new name on a desk is news as well.
    let rename = |pc: &mut KnownPc| pc.nickname = Some("Chloe Martin".into());
    teacher.handle.change_settings(|all| all.pcs.iter_mut().for_each(rename)).unwrap();
    soon(&teacher, "the new name", || database.desks() == ["Chloe Martin"]).await;
    // Whoever has nothing to say doesn't knock at the door.
    let visits = database.visits();
    teacher.handle.share_history_now();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(database.visits(), visits);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_lost_while_the_database_is_away() {
    let database = PretendDatabase::start(&password());
    database.refuse("57P03", "the database system is starting up");
    let identity = Identity::generate().unwrap();
    let copy = || Identity::from_private((*identity.private_bytes()).into()).unwrap();
    let Teacher { console, handle, folder, .. } = {
        let teacher = console_as(copy(), 1, "Amira Khan", &["amira"]).await;
        share(&teacher, &database);
        teacher
    };
    eventually("a problem", || handle.history().problem.is_some()).await;
    let state = handle.history();
    assert_eq!(state.problem.as_deref(), Some("the server is just starting or stopping"));
    assert!(state.again.is_some());
    handle.note("teacher.add", "Mr Diaz", "");
    let both_wait = || {
        handle.share_history_now();
        handle.history().waiting == 2
    };
    eventually("both wait", both_wait).await;
    let kept = handle.set_history(at(&database), None).unwrap();
    assert_eq!(kept.secret, password(), "the password stays for the same account");
    drop(handle);
    console.stop().await;
    assert_eq!((database.notes(), database.actions().len()), (0, 0));

    // It goes on after a restart, as soon as the password is there. It doesn't matter if
    // the last try from before gets through as well.
    database.accept();
    let teacher = Teacher::resume(folder, copy(), None).await;
    eventually("the password is missing", || teacher.handle.history().problem.is_some()).await;
    assert!(!teacher.handle.has_history_secret(&database.settings()));
    teacher.handle.set_history_secret(kept);
    all_there(&teacher).await;
    assert_eq!((database.notes(), database.actions().len()), (1, 1));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn consoles_see_each_others_pcs() {
    let database = PretendDatabase::start(&password());
    let one = console(1, "Amira Khan", &["amira", "ben"]).await;
    let other = console(2, "Dev Patel", &["dev"]).await;
    share(&one, &database);
    share(&other, &database);
    all_there(&one).await;
    all_there(&other).await;
    for teacher in [&one, &other] {
        until_there(teacher, &["amira", "ben", "dev"]).await;
        assert_eq!(users(teacher).await.1.len(), 2);
    }
    // Everyone only deletes what comes from the own PCs.
    let handle = one.handle.clone();
    tokio::task::spawn_blocking(move || handle.forget_usage()).await.unwrap().unwrap();
    until_there(&other, &["dev"]).await;
    let is_noted = || one.handle.settings().history.forget_before.is_none();
    eventually("that's done", is_noted).await;
    assert!(!one.handle.has_usage() && other.handle.has_usage());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_odd_entry_doesnt_keep_the_others_from_it() {
    let database = PretendDatabase::start(&password());
    database.refuse_text("odd one");
    let teacher = console(1, "Amira Khan", &["a", "b", "c", "the odd one", "e", "f", "g"]).await;
    for name in ["one", "the odd one", "three"] {
        teacher.handle.note("teacher.add", name, "");
    }
    share(&teacher, &database);
    eventually("the others are there", || database.notes() == 6 && database.actions().len() == 2)
        .await;
    assert_eq!(all_there(&teacher).await.waiting, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_database_gets_everything_anew() {
    let [first, second] = [(); 2].map(|()| PretendDatabase::start(&password()));
    let teacher = console(1, "Amira Khan", &["amira"]).await;
    share(&teacher, &first);
    eventually("the first one has it", || first.notes() == 1).await;
    share(&teacher, &second);
    eventually("the second one has it", || second.notes() == 1).await;

    let off = HistorySettings { is_on: false, ..at(&second) };
    let kept = teacher.handle.set_history(off, Some(Secret::default())).unwrap();
    assert!(kept.secret.is_empty());
    teacher.handle.note("teacher.add", "Mr Diaz", "");
    teacher.handle.share_history_now();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(second.actions(), Vec::<[String; 3]>::new());
    assert_eq!(teacher.handle.history(), HistoryState::default());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_may_be_allowed_to_write_only() {
    let database = PretendDatabase::start(&password());
    database.allow_only_writing();
    let teacher = console(1, "Amira Khan", &["amira"]).await;
    let tried = teacher.handle.try_history(&database.settings(), Some(Secret::new("x"))).await;
    assert_eq!(tried.unwrap_err().to_string(), "the user name or the password is wrong");
    let tried = teacher.handle.try_history(&database.settings(), None).await;
    assert_eq!(tried.unwrap_err().to_string(), "The password or secret key is missing.");
    let rights = teacher.handle.try_history(&database.settings(), Some(password())).await;
    assert_eq!(rights.unwrap(), Rights { write: true, read: false, delete: false });

    share(&teacher, &database);
    assert!(all_there(&teacher).await.problem.is_none(), "old entries simply stay");
    assert_eq!(database.notes(), 1);
    assert!(!teacher.handle.may_read_history());
    let read = teacher.handle.read_shared_usage(0..i64::MAX, drop, |(), _| {});
    let refused = read.await.unwrap_err();
    assert!(refused.starts_with("the account isn't allowed to do that"), "{refused}");
}
