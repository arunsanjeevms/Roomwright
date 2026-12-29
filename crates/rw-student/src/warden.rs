//! Keeps the rules of this PC: which ones apply, for how long, and how much time
//! everybody has left.
//!
//! The rules belong to the PC and not to a connection. They are kept on its disk and
//! hold after a restart, whoever signs in, and when no console is there.

use std::{path::PathBuf, sync::Arc, time::Duration};

use jiff::{SignedDuration, Timestamp};
use rw_policy::limits::{LimitAction, LimitStep};
use rw_proto::{
    MOST_MINUTES, Power, PowerAction, Refusal, Reply, RulesCommand, RulesState, ScreenState,
};
use rw_store::{Outcome, SettingsFile};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::spawn_blocking,
    time::{Instant, sleep, timeout},
};

use crate::{
    Deed, DeskHandle, Ending, Machine, MachineRules, News, Refused, RulesHere, RulesShown,
    SessionId, TimeLeft,
    caretaker::CaretakerHandle,
    desk::{Answering, Running},
    logbook::Logbook,
    rulebook::{Kept, Left, Moment, Reading, RuleBook, knows_zone},
    scene::Password,
};

/// A power cut costs the student nothing and the teacher this much at most.
const SAVE_EVERY: Duration = Duration::from_secs(60);
/// Other programs may change back what the rules have changed.
const ENFORCE_AGAIN: Duration = Duration::from_secs(5 * 60);
/// Seconds without touching anything. Someone who only reads still counts as there.
pub(crate) const AWAY_AFTER: u32 = 5 * 60;
/// While nothing can change by itself.
const LONG: Duration = Duration::from_secs(60 * 60);
/// So many wrong passwords in this time, and no more are looked at.
const MOST_WRONG: usize = 5;
const WRONG_FOR: Duration = Duration::from_secs(5 * 60);
/// Commands that nobody at a console gave.
const NO_SESSION: SessionId = SessionId(0);
/// How a teacher is called who only shows their password.
const TEACHER_HERE: &str = "A teacher at this PC";

/// What the PC itself has to say about its rules.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ToWarden {
    /// A teacher is there and wants to give more time.
    MoreTime { password: Password, minutes: u16 },
    /// Something that can't be done here, as a sentence.
    Problem(String),
}

struct Errand {
    from: String,
    command: RulesCommand,
    reply: Answering,
}

#[derive(Clone)]
pub(crate) struct WardenHandle {
    errands: mpsc::Sender<Errand>,
    state: watch::Receiver<RulesState>,
}

impl WardenHandle {
    pub(crate) async fn start_command(
        &self,
        from: String,
        command: RulesCommand,
    ) -> Result<Running, Refusal> {
        let (reply, answer) = oneshot::channel();
        let sent = self.errands.send(Errand { from, command, reply }).await;
        sent.map_err(|_| Refusal::Failed("this PC's service is stopping".into()))?;
        Ok(Running(answer))
    }

    pub(crate) fn state(&self) -> watch::Receiver<RulesState> {
        self.state.clone()
    }
}

/// What the machine should look like. It is brought in line again for each user,
/// because some rules are kept with the user's own settings.
#[derive(Clone, Default, PartialEq, Eq)]
struct Wanted {
    rules: MachineRules,
    user: Option<String>,
}

/// Whom the warden works with.
pub(crate) struct Helpers {
    pub(crate) machine: Arc<dyn Machine>,
    pub(crate) desk: DeskHandle,
    pub(crate) caretaker: CaretakerHandle,
    pub(crate) log: Arc<Logbook>,
}

pub(crate) struct Warden {
    file: SettingsFile<RuleBook>,
    book: RuleBook,
    saved: Instant,
    state: watch::Sender<RulesState>,
    /// `None` until the first look, so that a restart doesn't lift the rules for a
    /// moment.
    wanted: watch::Sender<Option<Wanted>>,
    /// What went wrong while changing Windows, and in the student's session.
    from_machine: watch::Receiver<Vec<String>>,
    from_session: Vec<String>,
    cant_save: Option<String>,
    own_door: mpsc::Sender<ToWarden>,
    /// What the desk knows.
    rules: Option<RulesHere>,
    time: Option<TimeLeft>,
    /// When wrong passwords were typed.
    wrong: Vec<Instant>,
    refused: Option<Refused>,
    helpers: Helpers,
}

impl Warden {
    /// Starts the warden with the rules in this file. They stop when every handle is
    /// gone, but what they changed about Windows stays.
    pub(crate) fn start(path: PathBuf, helpers: Helpers) -> WardenHandle {
        let file = SettingsFile::new(path);
        let (book, cant_read) = match file.load() {
            Ok(loaded) => (loaded.value, None),
            Err(error) => (RuleBook::default(), Some(error.to_string())),
        };
        if let Some(error) = &cant_read {
            tracing::error!(error, "the rules could not be read");
        }
        let (errands, inbox) = mpsc::channel(16);
        let (own_door, from_pc) = mpsc::channel(16);
        let (publish, state) = watch::channel(RulesState::default());
        let (wanted, wants) = watch::channel(None);
        let (problems, from_machine) = watch::channel(Vec::new());
        tokio::spawn(enforce(Arc::clone(&helpers.machine), wants, problems));
        let warden = Self {
            file,
            book,
            saved: Instant::now(),
            state: publish,
            wanted,
            from_machine,
            from_session: Vec::new(),
            cant_save: cant_read.map(|error| format!("The rules can't be read: {error}")),
            own_door,
            rules: None,
            time: None,
            wrong: Vec::new(),
            refused: None,
            helpers,
        };
        tokio::spawn(warden.work(inbox, from_pc));
        WardenHandle { errands, state }
    }

    async fn work(mut self, mut inbox: mpsc::Receiver<Errand>, mut pc: mpsc::Receiver<ToWarden>) {
        let mut status = self.helpers.desk.status();
        let mut problems = self.from_machine.clone();
        loop {
            let wait = self.look().await;
            tokio::select! {
                errand = inbox.recv() => match errand {
                    Some(errand) => self.take_on(errand).await,
                    None => break,
                },
                Some(message) = pc.recv() => self.hear(message).await,
                Ok(()) = status.changed() => {}
                Ok(()) = problems.changed() => {}
                () = sleep(wait) => {}
            }
        }
        if self.book.current().is_some() {
            self.save();
        }
    }

    /// Works out what applies now and tells everybody. Returns how long nothing
    /// changes by itself.
    async fn look(&mut self) -> Duration {
        let status = self.helpers.desk.status().borrow().clone();
        let (now, ms) = self.helpers.machine.clock();
        let is_there = matches!(status.screen, ScreenState::Live | ScreenState::Unavailable);
        let moment = Moment {
            now,
            ms,
            user: status.user.as_deref(),
            is_admin: status.is_admin,
            is_active: is_there && status.idle_seconds < AWAY_AFTER,
        };
        let reading = self.book.read(&moment);
        if let Some(ended) = &reading.ended {
            let name = ended.rules.set.name.clone();
            self.log(&ended.from, "rules.end", name, Outcome::Done);
            self.save();
        }
        let was_counting = self.time.is_some();
        self.tell_machine(&reading, status.user.clone());
        self.tell_desk(&reading, status.is_admin).await;
        self.tell_time(&reading, now).await;
        let state = RulesState { rules: self.book.in_place(&reading), problems: self.problems() };
        self.state.send_if_modified(|current| {
            let is_new = *current != state;
            if is_new {
                *current = state;
            }
            is_new
        });
        if let Some(Left { step: LimitStep::ActNow(action), .. }) = reading.left {
            // Before the PC goes, or everybody would start afresh afterwards.
            self.save();
            self.time_is_up(status.user.unwrap_or_default(), action).await;
        } else {
            let is_counting = reading.left.is_some();
            let is_due = is_counting && self.saved.elapsed() >= SAVE_EVERY;
            if is_due || (was_counting && !is_counting) {
                self.save();
            }
        }
        self.book.quiet_for(now, &reading).unwrap_or(LONG)
    }

    fn on(&self, reading: &Reading) -> Option<&Kept> {
        self.book.current().filter(|_| reading.on)
    }

    fn tell_machine(&self, reading: &Reading, user: Option<String>) {
        let rules = self.on(reading).map(|kept| {
            let set = &kept.rules.set;
            let browsers = set.sites.browser_lists();
            MachineRules {
                devices: set.devices,
                screen: set.screen,
                browsers: (!browsers.block.is_empty()).then_some(browsers),
                block_internet: set.block_internet,
            }
        });
        let wanted = Some(Wanted { rules: rules.unwrap_or_default(), user });
        self.wanted.send_if_modified(|current| {
            let is_new = *current != wanted;
            if is_new {
                *current = wanted;
            }
            is_new
        });
    }

    async fn tell_desk(&mut self, reading: &Reading, is_admin: bool) {
        let rules = self.on(reading).map(|kept| {
            let mut set = kept.rules.set.clone();
            // It isn't for them, so they needn't read about it.
            set.limit = set.limit.filter(|limit| limit.applies_to(is_admin));
            RulesHere {
                shown: RulesShown {
                    from: kept.from.clone(),
                    lines: set.summary(),
                    name: set.name,
                    until: kept.rules.until,
                },
                loudest: set.sound.and_then(|sound| sound.loudest()),
                apps: set.apps,
                sites: set.sites,
            }
        });
        if rules != self.rules {
            self.from_session.clear();
            self.rules.clone_from(&rules);
            self.helpers.desk.rules(rules, self.own_door.clone()).await;
        }
    }

    async fn tell_time(&mut self, reading: &Reading, now: Timestamp) {
        let limited = self.on(reading).and_then(|kept| {
            let limit = kept.rules.set.limit.as_ref()?;
            Some((limit.action, limit.warning.clone(), kept.rules.password.is_some()))
        });
        let time = reading.left.zip(limited.as_ref()).map(|(left, (action, _, can_extend))| {
            let ending = match left.step {
                LimitStep::Countdown { seconds_left } => {
                    Some(self.ending((*action).into(), now, seconds_left))
                }
                LimitStep::ActNow(action) => Some(self.ending(action.into(), now, 0)),
                LimitStep::Fine { .. } | LimitStep::Warn => None,
            };
            let (can_extend, refused) = (*can_extend, self.refused.clone());
            TimeLeft { minutes: left.minutes(), ending, can_extend, refused }
        });
        if time != self.time {
            self.time.clone_from(&time);
            self.helpers.desk.time(time).await;
        }
        if let (Some(Left { step: LimitStep::Warn, .. }), Some((_, Some(text), _)), Some(kept)) =
            (reading.left, limited, self.on(reading))
        {
            let minutes = reading.left.map_or(0, Left::minutes);
            let deed = Deed::TimeIsShort { minutes, text };
            self.helpers.desk.tell(News { from: kept.from.clone(), deed }).await;
        }
    }

    /// When the countdown ends. It stays where it is while the seconds go by.
    fn ending(&self, action: PowerAction, now: Timestamp, seconds_left: u32) -> Ending {
        let at = now + SignedDuration::from_secs(i64::from(seconds_left));
        let before = self.time.as_ref().and_then(|time| time.ending.as_ref());
        let same = before.filter(|before| {
            let is_near = before.at.duration_since(at).unsigned_abs() < Duration::from_secs(2);
            before.action == action && (is_near || seconds_left == 0)
        });
        same.cloned().unwrap_or(Ending { action, at })
    }

    fn problems(&self) -> Vec<String> {
        let kept = self.book.current();
        let zone = kept.map(|kept| &kept.rules.time_zone).filter(|zone| !knows_zone(zone));
        let action = kept.and_then(|kept| kept.rules.set.limit.as_ref()).map(|limit| limit.action);
        let cant_leave = action
            .and_then(|action| self.helpers.machine.can(action.into()).err())
            .map(|reason| format!("It only locks when the time is up, because {reason}"));
        self.cant_save
            .iter()
            .cloned()
            .chain(self.from_machine.borrow().iter().cloned())
            .chain(self.from_session.iter().cloned())
            .chain(zone.map(|zone| {
                format!("It doesn't know the time zone {zone}, so times follow its own")
            }))
            .chain(cant_leave)
            .collect()
    }

    async fn take_on(&mut self, errand: Errand) {
        let Errand { from, command, reply } = errand;
        let result = self.carry_out(from, command).await;
        // The answer comes after everything that follows from the command.
        self.look().await;
        self.helpers.desk.catch_up().await;
        let _ = reply.send(result);
    }

    async fn carry_out(&mut self, from: String, command: RulesCommand) -> Result<Reply, Refusal> {
        if !command.is_valid() {
            return Err(Refusal::Unsupported);
        }
        match command {
            RulesCommand::Use(rules) => self.book.put(from, *rules),
            RulesCommand::Update(rules) => self.book.update(&rules),
            RulesCommand::TakeAway => drop(self.book.take_away()),
            RulesCommand::Pause(paused) => {
                if !self.book.pause(paused) {
                    return Err(Refusal::Failed("there are no rules on this PC".into()));
                }
            }
            RulesCommand::MoreTime(minutes) => self.give(from, minutes).await?,
        }
        self.save();
        Ok(Reply::Done)
    }

    async fn give(&mut self, from: String, minutes: u16) -> Result<(), Refusal> {
        if self.helpers.desk.status().borrow().user.is_none() {
            return Err(Refusal::NoUser);
        }
        if !self.book.give(minutes) {
            let reason = "nobody's time is limited on this PC right now";
            return Err(Refusal::Failed(reason.into()));
        }
        self.refused = None;
        let deed = Deed::GaveTime(u32::from(minutes));
        self.helpers.desk.tell(News { from, deed }).await;
        Ok(())
    }

    async fn hear(&mut self, message: ToWarden) {
        match message {
            ToWarden::Problem(problem) => {
                if !self.from_session.contains(&problem) {
                    self.from_session.push(problem);
                }
            }
            ToWarden::MoreTime { password, minutes } => {
                let minutes = minutes.clamp(1, MOST_MINUTES);
                let result = match self.check(password).await {
                    Ok(()) => {
                        let given = self.give(TEACHER_HERE.into(), minutes).await;
                        given.map_err(|refusal| refusal.to_string())
                    }
                    Err(reason) => Err(reason),
                };
                if let Err(reason) = &result {
                    let number = self.refused.as_ref().map_or(1, |refused| refused.number + 1);
                    self.refused = Some(Refused { number, reason: reason.clone() });
                } else {
                    self.save();
                }
                let outcome = result.map_or_else(Outcome::Refused, |()| Outcome::Done);
                self.log(TEACHER_HERE, "rules.more-time", format!("{minutes} minutes"), outcome);
            }
        }
    }

    /// Whether this is the teacher's password. After too many wrong ones, even the
    /// right one has to wait.
    async fn check(&mut self, typed: Password) -> Result<(), String> {
        self.wrong.retain(|at| at.elapsed() < WRONG_FOR);
        if self.wrong.len() >= MOST_WRONG {
            return Err("There were too many wrong passwords. Try again in a few minutes".into());
        }
        let password = self.book.current().and_then(|kept| kept.rules.password.clone());
        let Some(password) = password else {
            return Err("No password is set for this".into());
        };
        // Checking takes a moment on purpose.
        let is_right = spawn_blocking(move || password.is(&typed.0)).await.unwrap_or_default();
        if !is_right {
            self.wrong.push(Instant::now());
            return Err("That isn't the password".into());
        }
        self.wrong.clear();
        Ok(())
    }

    async fn time_is_up(&mut self, user: String, action: LimitAction) {
        let from = self.book.current().map(|kept| kept.from.clone()).unwrap_or_default();
        let mut result = self.leave(&from, action.into()).await;
        let mut done = action;
        if result.is_err() && action != LimitAction::Lock {
            // Not every PC can hibernate, but each can lock.
            (result, done) = (self.leave(&from, PowerAction::Lock).await, LimitAction::Lock);
        }
        let what = match done {
            LimitAction::SignOut => "signed out",
            LimitAction::Lock => "locked",
            LimitAction::ShutDown => "shut down",
            LimitAction::Restart => "restarted",
            LimitAction::Sleep => "sent to sleep",
            LimitAction::Hibernate => "hibernated",
        };
        let outcome =
            result.map_or_else(|why| Outcome::Refused(why.to_string()), |_| Outcome::Done);
        self.log(&from, "rules.time-up", format!("{user}: {what}"), outcome);
    }

    async fn leave(&self, from: &str, action: PowerAction) -> Result<Reply, Refusal> {
        let power = Power { action, seconds: 0, force: true };
        let caretaker = &self.helpers.caretaker;
        caretaker.start_command(NO_SESSION, from.to_owned(), Some(power)).await?.finish().await
    }

    fn save(&mut self) {
        self.saved = Instant::now();
        let result = self.file.save(&self.book);
        self.cant_save = result.err().map(|error| {
            tracing::error!(%error, "the rules could not be saved");
            format!("The rules can't be saved, so a restart ends them: {error}")
        });
    }

    fn log(&self, actor: &str, action: &str, detail: String, outcome: Outcome) {
        self.helpers.log.note(actor, action, detail, outcome);
    }
}

/// Changes Windows on the side, because that can take a while.
async fn enforce(
    machine: Arc<dyn Machine>,
    mut wanted: watch::Receiver<Option<Wanted>>,
    problems: watch::Sender<Vec<String>>,
) {
    if wanted.wait_for(Option::is_some).await.is_err() {
        return;
    }
    loop {
        let rules = wanted.borrow_and_update().clone().unwrap_or_default().rules;
        let machine = Arc::clone(&machine);
        let found = spawn_blocking(move || machine.enforce(&rules)).await;
        let found = found.unwrap_or_else(|error| vec![error.to_string()]);
        problems.send_if_modified(|current| {
            let is_new = *current != found;
            if is_new {
                *current = found;
            }
            is_new
        });
        // An hour later somebody may have changed it back.
        if let Ok(Err(_)) = timeout(ENFORCE_AGAIN, wanted.changed()).await {
            return;
        }
    }
}
