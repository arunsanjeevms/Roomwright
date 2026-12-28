//! Rules, from the console to the student PC and back.

mod common;

use std::time::Duration;

use common::{Student, Teacher, connected, eventually};
use jiff::Timestamp;
use rw_console::{
    ConsoleEvent, ConsoleHandle, Delivery, LinkState, LoggedAction, Outcome, RequestError,
    RulesOrder,
};
use rw_link::Identity;
use rw_policy::{
    apps::{AppPattern, AppPolicy, ListMode},
    limits::{DailyLimit, LimitAction},
    password::HashedPassword,
    ruleset::{DeviceRules, Percent, RuleSet, SoundRule},
    sites::{OnBlock, SitePattern, SitePolicy},
};
use rw_proto::{Blocked, Command, PowerAction, PublicKey, Refusal, Role, RulesCommand, RulesState};
use rw_store::ActionLog;
use rw_student::{Deed, MachineRules, News, Password, StudentAction};

/// Writes a set of rules down, as the teacher does before using it.
fn write(teacher: &ConsoleHandle, set: RuleSet) -> RulesOrder {
    let id = set.id;
    let written = teacher.change_settings(|settings| {
        settings.rules.sets.retain(|old| old.id != id);
        settings.rules.sets.push(set);
    });
    written.unwrap();
    RulesOrder::Use { set: id, until: None }
}

fn no_games() -> RuleSet {
    let hopper = vec![AppPattern::parse("starhopper").unwrap()];
    RuleSet {
        id: 20,
        name: "No games".into(),
        apps: AppPolicy { mode: ListMode::BlockListed, patterns: hopper },
        sites: SitePolicy {
            mode: ListMode::BlockListed,
            patterns: vec![SitePattern::parse("starhopper.example").unwrap()],
            on_block: OnBlock::ShowNotice("Not now.".into()),
            ..SitePolicy::default()
        },
        devices: DeviceRules { block_printing: true, ..DeviceRules::default() },
        sound: Some(SoundRule { muted: false, volume_percent: Percent::new(30).ok() }),
        ..RuleSet::default()
    }
}

fn limited(minutes: u32) -> RuleSet {
    let limit = DailyLimit {
        minutes,
        countdown_secs: 60,
        warning: Some("Save your work".into()),
        action: LimitAction::SignOut,
        include_admins: true,
    };
    RuleSet { id: 30, name: "A little".into(), limit: Some(limit), ..RuleSet::default() }
}

fn is_rules(key: PublicKey, check: impl Fn(&RulesState) -> bool) -> impl Fn(&ConsoleEvent) -> bool {
    move |event| matches!(event, ConsoleEvent::Rules { pc, state } if *pc == key && check(state))
}

fn has_minutes(state: &RulesState, minutes: Option<u32>) -> bool {
    state.rules.as_ref().is_some_and(|rules| rules.minutes_left == minutes)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rules_are_kept_by_the_pc_and_known_to_everybody() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    teacher.wait_for("a PC without rules", is_rules(key, |state| state.rules.is_none())).await;
    let order = write(&teacher.handle, no_games());
    assert_eq!(teacher.handle.order_rules(&key, order).await, Ok(Delivery::Done));

    let place = |state: &RulesState| state.rules.clone().is_some_and(|rules| rules.on);
    let event = teacher.wait_for("the rules", is_rules(key, place)).await;
    let ConsoleEvent::Rules { state, .. } = event else { unreachable!() };
    let rules = state.rules.unwrap();
    assert_eq!((rules.name.as_str(), rules.from.as_str()), ("No games", "Ms Okonkwo"));
    assert_eq!((rules.id, rules.until, rules.minutes_left), (20, None, None));
    assert!(state.problems.is_empty(), "{:?}", state.problems);

    // The student reads what they are, and Windows follows.
    let shown = student.pc.scene().rules.unwrap();
    assert_eq!((shown.name.as_str(), shown.from.as_str()), ("No games", "Ms Okonkwo"));
    assert!(shown.lines.contains(&"1 website is blocked".to_owned()), "{:?}", shown.lines);
    let told = student.pc.news().iter().any(|news| news.deed == Deed::SetRules("No games".into()));
    assert!(told, "{:?}", student.pc.news());
    assert_eq!(student.pc.loudest(), Some(30));
    eventually("Windows follows", || student.pc.enforced().devices.block_printing).await;
    let lists = student.pc.enforced().browsers.unwrap();
    assert_eq!(lists.block, ["starhopper.example"]);

    // A break, and then no rules at all.
    let pause = |paused| Command::Rules(RulesCommand::Pause(paused));
    teacher.handle.request(&key, pause(true)).await.unwrap();
    assert_eq!((student.pc.scene().rules, student.pc.loudest()), (None, None));
    eventually("Windows is as before", || student.pc.enforced() == MachineRules::default()).await;
    teacher.handle.request(&key, pause(false)).await.unwrap();
    assert!(student.pc.scene().rules.is_some());
    let away = teacher.handle.order_rules(&key, RulesOrder::TakeAway).await;
    assert_eq!((away, student.pc.scene().rules), (Ok(Delivery::Done), None));
    assert_eq!(student.pc.news().last().unwrap().deed, Deed::LiftedRules);
    teacher.wait_for("no rules", is_rules(key, |state| state.rules.is_none())).await;
    let refused = teacher.handle.request(&key, pause(true)).await;
    assert!(matches!(refused, Err(RequestError::Refused(Refusal::Failed(_)))), "{refused:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_the_rules_dont_allow_goes_and_the_teacher_hears_of_it() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    let order = write(&teacher.handle, no_games());
    teacher.handle.order_rules(&key, order).await.unwrap();
    // The one from before may stay for a moment, so that work can be saved.
    let warned = || {
        let news = student.pc.news();
        news.iter().any(|news| matches!(news.deed, Deed::StoppingProgram { .. }))
    };
    eventually("the student is warned", warned).await;

    student.pc.open_page("rivers.example", "Rivers");
    student.pc.open_page("www.starhopper.example/play", "Play now");
    let blocked = |what: Blocked| {
        move |event: &ConsoleEvent| {
            matches!(event, ConsoleEvent::Blocked { pc, what: found }
                if *pc == key && *found == what)
        }
    };
    let site = Blocked::Site("starhopper.example".into());
    teacher.wait_for("the page", blocked(site.clone())).await;
    let left = Deed::LeftPage { what: site, text: Some("Not now.".into()) };
    eventually("the student is told", || {
        student.pc.news().iter().any(|news| news.from == "Ms Okonkwo" && news.deed == left)
    })
    .await;
    student.pc.open_program("Star Hopper 2", "starhopper.exe");
    teacher.wait_for("the program", blocked(Blocked::Program("Star Hopper 2".into()))).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pc_that_is_away_gets_its_rules_when_it_comes_back() {
    let mut teacher = Teacher::start(None).await;
    let identity = Identity::generate().unwrap();
    let private = *identity.private_bytes();
    let again = || Identity::from_private(private.into()).unwrap();
    let student = Student::start(1, vec![teacher.enrolment(Role::Teacher).into()]).await;
    // The first connection makes the PC known. Then it is switched off.
    let folder = student.folder;
    student.node.stop().await;
    let student = Student::resume(folder, 1, again(), 0).await;
    let (key, port) = (student.node.public_key(), student.node.address().port());
    teacher.handle.add_by_address(student.address()).await.unwrap();
    teacher.wait_for_link(key, LinkState::Online).await;
    let Student { node, folder, .. } = student;
    node.stop().await;
    teacher.wait_for_link(key, LinkState::Offline).await;

    let order = write(&teacher.handle, no_games());
    let result = teacher.handle.order_rules(&key, order.clone()).await;
    assert_eq!(result, Ok(Delivery::Later));
    assert_eq!(teacher.handle.settings().rules.waiting_for(&key), Some(&order));

    let student = Student::resume(folder, 1, again(), port).await;
    let is_there = |state: &RulesState| state.rules.is_some();
    teacher.wait_for("the rules", is_rules(key, is_there)).await;
    let handle = teacher.handle.clone();
    eventually("nothing waits", || handle.settings().rules.waiting.is_empty()).await;

    // They are still there after a restart, with nobody around.
    drop((teacher, handle));
    let Student { node, folder, .. } = student;
    node.stop().await;
    let student = Student::resume(folder, 1, again(), 0).await;
    eventually("the rules are back", || student.pc.scene().rules.is_some()).await;
    eventually("in Windows too", || student.pc.enforced().devices.block_printing).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn when_the_time_is_up_the_student_is_signed_out() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    let set_password = teacher.handle.change_settings(|settings| {
        settings.rules.password = Some(HashedPassword::new("open sesame", [1; 16]).unwrap());
    });
    set_password.unwrap();
    let refused = teacher.handle.request(&key, Command::Rules(RulesCommand::MoreTime(5))).await;
    assert!(matches!(refused, Err(RequestError::Refused(Refusal::Failed(_)))), "{refused:?}");

    let order = write(&teacher.handle, limited(0));
    teacher.handle.order_rules(&key, order).await.unwrap();
    teacher.wait_for("no time", is_rules(key, |state| has_minutes(state, Some(0)))).await;
    let time = student.pc.scene().time.unwrap();
    let ending = time.ending.unwrap();
    assert_eq!(ending.action, PowerAction::SignOut);
    let left = ending.at.duration_since(Timestamp::now()).as_secs();
    assert!((55..=60).contains(&left), "{left}");

    // A teacher at the PC gives more time, once they have the password right.
    assert!(time.can_extend && time.refused.is_none());
    let more = |typed: &str| {
        let password = Password(typed.into());
        student.desk.student(StudentAction::MoreTime { password, minutes: 2 });
    };
    more("open says me");
    let refused = || student.pc.scene().time.and_then(|time| time.refused).is_some();
    eventually("the wrong password is refused", refused).await;
    more("open sesame");
    let has_time = || student.pc.scene().time.is_some_and(|time| time.minutes == 2);
    eventually("there is more time", has_time).await;
    let time = student.pc.scene().time.unwrap();
    assert!(time.ending.is_none() && time.refused.is_none(), "{time:?}");
    teacher.handle.request(&key, Command::Rules(RulesCommand::MoreTime(1))).await.unwrap();
    assert_eq!(student.pc.scene().time.unwrap().minutes, 3);
    let given = |news: &News| news.from == "Ms Okonkwo" && news.deed == Deed::GaveTime(1);
    assert!(student.pc.news().iter().any(given), "{:?}", student.pc.news());

    // The time goes by. More than a minute at once would count as sleep.
    let let_pass = async |seconds| {
        student.pc.let_pass(Duration::from_secs(seconds));
        // Every command makes the warden look at the clock.
        let look = Command::Rules(RulesCommand::Pause(false));
        teacher.handle.request(&key, look).await.unwrap();
        student.pc.scene().time.unwrap()
    };
    for _ in 0..3 {
        assert_eq!(let_pass(50).await.ending, None);
    }
    let last = let_pass(40).await;
    assert!(last.minutes == 0 && last.ending.is_some(), "the last countdown runs: {last:?}");
    let_pass(50).await;
    assert!(student.pc.went().is_empty());
    let_pass(20).await;
    eventually("they are signed out", || !student.pc.went().is_empty()).await;
    assert_eq!(student.pc.went(), [(PowerAction::SignOut, true)]);

    // The PC has it all in its own log.
    let Student { node, folder, .. } = student;
    node.stop().await;
    let log = ActionLog::open(folder.path().join("actions.redb")).unwrap();
    let actions = log.between(Timestamp::MIN, Timestamp::MAX, 100).unwrap();
    let find = |action: &str| -> Vec<&LoggedAction> {
        actions.iter().filter(|entry| entry.record.action == action).collect()
    };
    let time_up = find("rules.time-up");
    assert_eq!(time_up.len(), 1);
    assert_eq!(time_up[0].record.detail, "student1: signed out");
    let given = find("rules.more-time");
    let actors: Vec<_> = given.iter().rev().map(|entry| entry.record.actor.as_str()).collect();
    let teacher_here = "A teacher at this PC";
    assert_eq!(actors, ["Ms Okonkwo", teacher_here, teacher_here, "Ms Okonkwo"]);
    let wrong = Outcome::Refused("That isn't the password".into());
    assert_eq!(given[2].record.outcome, wrong);
    let text = format!("{actions:?}");
    assert!(!text.contains("sesame") && !text.contains("open says me"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_can_guess_the_password_by_trying() {
    let (teacher, student, key) = connected(Role::Teacher).await;
    let set_password = teacher.handle.change_settings(|settings| {
        settings.rules.password = Some(HashedPassword::new("open sesame", [1; 16]).unwrap());
    });
    set_password.unwrap();
    let order = write(&teacher.handle, limited(5));
    teacher.handle.order_rules(&key, order).await.unwrap();
    let reason = || student.pc.scene().time.and_then(|time| time.refused);
    for number in 1..=5 {
        let password = Password(format!("guess {number}"));
        student.desk.student(StudentAction::MoreTime { password, minutes: 10 });
        eventually("it is refused", || reason().is_some_and(|it| it.number == number)).await;
        assert_eq!(reason().unwrap().reason, "That isn't the password");
    }
    // Now even the right one doesn't help for a while.
    let password = Password("open sesame".into());
    student.desk.student(StudentAction::MoreTime { password, minutes: 10 });
    eventually("it is refused", || reason().is_some_and(|it| it.number == 6)).await;
    assert!(reason().unwrap().reason.contains("too many"));
    assert_eq!(student.pc.scene().time.unwrap().minutes, 5);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rules_need_a_teacher_and_make_sense() {
    let (teacher, student, key) = connected(Role::Viewer).await;
    let order = write(&teacher.handle, no_games());
    let refused = teacher.handle.order_rules(&key, order).await;
    let needs = RequestError::Refused(Refusal::NeedsRole(Role::Teacher));
    assert_eq!((refused, student.pc.scene().rules), (Err(needs), None));
    // One that failed isn't tried again later, and one that is gone can't be used.
    assert!(teacher.handle.settings().rules.waiting.is_empty());
    let gone = teacher.handle.order_rules(&key, RulesOrder::Use { set: 99, until: None }).await;
    assert!(matches!(gone, Err(RequestError::Refused(Refusal::Failed(_)))));

    let (teacher, student, key) = connected(Role::Teacher).await;
    let mut silly = limited(60);
    silly.limit.as_mut().unwrap().countdown_secs = 0;
    let order = write(&teacher.handle, silly);
    let refused = teacher.handle.order_rules(&key, order).await;
    let unsupported = RequestError::Refused(Refusal::Unsupported);
    assert_eq!((refused, student.pc.scene().rules), (Err(unsupported), None));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_a_pc_cant_do_is_told() {
    let (mut teacher, student, key) = connected(Role::Teacher).await;
    student.pc.break_down(Some("the printer service can't be stopped"));
    let mut set = no_games();
    let limit = limited(60).limit.unwrap();
    set.limit = Some(DailyLimit { action: LimitAction::Hibernate, ..limit });
    let order = write(&teacher.handle, set);
    teacher.handle.order_rules(&key, order).await.unwrap();
    let both = |state: &RulesState| {
        let has = |part: &str| state.problems.iter().any(|problem| problem.contains(part));
        has("printer service") && has("only locks")
    };
    teacher.wait_for("both problems", is_rules(key, both)).await;
}
