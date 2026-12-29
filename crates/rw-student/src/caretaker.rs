//! Looks after the PC as a whole, whoever is signed in and also when nobody is.
//!
//! A countdown to switching off belongs here and not to the desk: it has to reach
//! its end even if the student signs out early or the teacher has gone home.

use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

use jiff::{SignedDuration, Timestamp};
use rw_policy::{
    ruleset::{DeviceRules, ScreenRules},
    sites::BrowserLists,
};
use rw_proto::{
    Command, HardwareAddress, Power, PowerAction, PowerState, Refusal, Reply, Role, RunCommand,
    SystemReport,
};
use rw_store::Outcome;
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::spawn_blocking,
    time::{Instant, sleep_until},
};

use crate::{
    DeskHandle, Inventory, Leaving, SessionId,
    desk::{Answering, Running, aside},
    logbook::Logbook,
};

/// The answer has to be on its way before the PC goes.
const ANSWER_FIRST: Duration = Duration::from_millis(250);
/// Windows ends one program after the other. If the PC is still there after this
/// long, something has stopped it.
const WINDING_DOWN: Duration = Duration::from_secs(20);

/// What rules change about the PC itself, whoever uses it. The default changes
/// nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MachineRules {
    pub devices: DeviceRules,
    pub screen: ScreenRules,
    /// For browsers, which can keep to a list of websites by themselves.
    pub browsers: Option<BrowserLists>,
    pub block_internet: bool,
}

/// One copy of a program that is running, seen or unseen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessCost {
    pub process: u32,
    pub started: Timestamp,
    /// What people call it.
    pub name: String,
    /// Its file, such as "winword.exe".
    pub file: String,
    /// Processor time since it started, on all cores together.
    pub processor: Duration,
    /// In bytes.
    pub memory: u64,
}

/// What the caretaker, the warden and the notekeeper need from Windows, or from a
/// stand-in during tests. Every error is a sentence for the teacher.
pub trait Machine: Send + Sync + 'static {
    /// Whether this PC can do it at all. Many can't hibernate.
    fn can(&self, action: PowerAction) -> Result<(), String>;
    /// Switches the PC off, restarts it or sends it to sleep. From sleep it returns
    /// only when the PC is awake again.
    fn power(&self, action: PowerAction, force: bool) -> Result<(), String>;
    /// The network cards that can wake this PC.
    fn cards(&self) -> Vec<HardwareAddress>;
    /// Brings Windows in line with these rules, and takes back whatever older ones
    /// have changed. It may be asked again for the same rules at any time. Returns
    /// what it couldn't do.
    fn enforce(&self, rules: &MachineRules) -> Vec<String>;
    /// Everything that runs on this PC and can be looked at.
    fn processes(&self) -> Vec<ProcessCost>;
    /// The hardware that this PC consists of and that is plugged in.
    fn equipment(&self) -> Inventory;
    /// What this PC is and has, and who uses it. That may take a few seconds.
    fn report(&self) -> SystemReport;
    /// What time it is, and the milliseconds of a clock that only runs forward.
    fn clock(&self) -> (Timestamp, u64) {
        real_clock()
    }
}

pub(crate) fn real_clock() -> (Timestamp, u64) {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    let ms = START.elapsed().as_millis();
    (Timestamp::now(), u64::try_from(ms).unwrap_or(u64::MAX))
}

/// Whether the PC is about to be left. Every console is told.
#[derive(Clone, Debug, Default)]
pub(crate) enum Departure {
    #[default]
    Staying,
    Leaving {
        action: PowerAction,
        at: Instant,
    },
    Stuck {
        action: PowerAction,
        reason: String,
    },
}

impl Departure {
    pub(crate) fn state(&self) -> PowerState {
        match self {
            Self::Staying => PowerState::Staying,
            Self::Leaving { action, at } => {
                let left = at.saturating_duration_since(Instant::now());
                let seconds = left.as_millis().div_ceil(1000);
                PowerState::Leaving { action: *action, seconds: seconds as u32 }
            }
            Self::Stuck { action, reason } => {
                PowerState::Stuck { action: *action, reason: reason.clone() }
            }
        }
    }
}

struct Errand {
    session: SessionId,
    from: String,
    /// A new countdown, or `None` to call off the one that is running.
    power: Option<Power>,
    reply: Answering,
}

#[derive(Clone)]
pub(crate) struct CaretakerHandle {
    machine: Arc<dyn Machine>,
    errands: mpsc::Sender<Errand>,
    departure: watch::Receiver<Departure>,
}

impl CaretakerHandle {
    /// Takes on a command that is about the whole PC.
    pub(crate) async fn start_command(
        &self,
        session: SessionId,
        from: String,
        power: Option<Power>,
    ) -> Result<Running, Refusal> {
        let (reply, answer) = oneshot::channel();
        let sent = self.errands.send(Errand { session, from, power, reply }).await;
        sent.map_err(|_| Refusal::Failed("this PC's service is stopping".into()))?;
        Ok(Running(answer))
    }

    pub(crate) fn departure(&self) -> watch::Receiver<Departure> {
        self.departure.clone()
    }

    pub(crate) async fn cards(&self) -> Vec<HardwareAddress> {
        let machine = Arc::clone(&self.machine);
        spawn_blocking(move || machine.cards()).await.unwrap_or_default()
    }

    /// Looks up what a console with this role may know about the PC.
    pub(crate) fn report(&self, role: Role) -> Running {
        let machine = Arc::clone(&self.machine);
        let (reply, answer) = oneshot::channel();
        aside(reply, move || {
            Ok(Reply::System(Box::new(machine.report().for_role(role).within_limits())))
        });
        Running(answer)
    }
}

/// A countdown, or what follows from it.
struct Plan {
    session: SessionId,
    from: String,
    power: Power,
    /// Whom it was meant for. Nobody else may be signed out or locked.
    user: Option<String>,
    due: Instant,
    /// Windows knows already and is on it.
    under_way: bool,
}

pub(crate) struct Caretaker {
    machine: Arc<dyn Machine>,
    desk: DeskHandle,
    log: Arc<Logbook>,
    plan: Option<Plan>,
    departure: watch::Sender<Departure>,
}

impl Caretaker {
    /// Starts the caretaker. They stop when every handle is gone, and with them a
    /// countdown that is still running.
    pub(crate) fn start(
        machine: Arc<dyn Machine>,
        desk: DeskHandle,
        log: Arc<Logbook>,
    ) -> CaretakerHandle {
        let (errands, inbox) = mpsc::channel(16);
        let (publish, departure) = watch::channel(Departure::Staying);
        let caretaker =
            Self { machine: Arc::clone(&machine), desk, log, plan: None, departure: publish };
        tokio::spawn(caretaker.work(inbox));
        CaretakerHandle { machine, errands, departure }
    }

    async fn work(mut self, mut inbox: mpsc::Receiver<Errand>) {
        loop {
            let due = self.plan.as_ref().map(|plan| plan.due);
            tokio::select! {
                errand = inbox.recv() => match errand {
                    Some(errand) => self.take_on(errand).await,
                    None => break,
                },
                () = until(due) => self.time_is_up().await,
            }
        }
        self.desk.announce(None).await;
    }

    async fn take_on(&mut self, errand: Errand) {
        let Errand { session, from, power, reply } = errand;
        let result = match power {
            None => {
                self.stay().await;
                Ok(Reply::Done)
            }
            Some(power) => self.plan(session, from, power).await,
        };
        let _ = reply.send(result);
    }

    async fn plan(
        &mut self,
        session: SessionId,
        from: String,
        power: Power,
    ) -> Result<Reply, Refusal> {
        if !RunCommand::Power(power).is_valid() {
            return Err(Refusal::Unsupported);
        }
        let user = self.user();
        if power.action.is_personal() && user.is_none() {
            return Err(Refusal::NoUser);
        }
        self.machine.can(power.action).map_err(Refusal::Failed)?;
        let wait = Duration::from_secs(u64::from(power.seconds));
        let due = Instant::now() + wait.max(ANSWER_FIRST);
        if power.seconds > 0 {
            let at = Timestamp::now() + SignedDuration::from_secs(i64::from(power.seconds));
            let notice = Leaving { from: from.clone(), action: power.action, at };
            self.desk.announce(Some(notice)).await;
        } else {
            self.desk.announce(None).await;
        }
        self.departure.send_replace(Departure::Leaving { action: power.action, at: due });
        self.plan = Some(Plan { session, from, power, user, due, under_way: false });
        Ok(Reply::Done)
    }

    fn user(&self) -> Option<String> {
        self.desk.status().borrow().user.clone()
    }

    async fn stay(&mut self) {
        self.plan = None;
        self.departure.send_if_modified(|departure| {
            let was_leaving = !matches!(departure, Departure::Staying);
            *departure = Departure::Staying;
            was_leaving
        });
        self.desk.announce(None).await;
    }

    async fn time_is_up(&mut self) {
        let Some(mut plan) = self.plan.take() else { return };
        let action = plan.power.action;
        let is_meant = !action.is_personal() || plan.user == self.user();
        if plan.under_way || !is_meant {
            return self.stay().await;
        }
        match self.carry_out(&plan).await {
            Ok(()) if matches!(action, PowerAction::ShutDown | PowerAction::Restart) => {
                plan.under_way = true;
                plan.due = Instant::now() + WINDING_DOWN;
                self.plan = Some(plan);
            }
            Ok(()) => self.stay().await,
            Err(reason) => {
                tracing::warn!(?action, reason, "Windows didn't do it");
                // The request was granted long before, so this gets a line of its own.
                let name = Command::Run(RunCommand::Power(plan.power)).audit_name();
                self.log.note(&plan.from, name, String::new(), Outcome::Refused(reason.clone()));
                self.desk.announce(None).await;
                self.departure.send_replace(Departure::Stuck { action, reason });
            }
        }
    }

    async fn carry_out(&self, plan: &Plan) -> Result<(), String> {
        let Power { action, force, .. } = plan.power;
        if action.is_personal() {
            let command = Command::Run(RunCommand::Power(Power { seconds: 0, ..plan.power }));
            let result = match self.desk.start_command(plan.session, command).await {
                Ok(running) => running.finish().await,
                Err(refusal) => Err(refusal),
            };
            return match result {
                // Whoever was signed out can't confirm it any more.
                Ok(_) | Err(Refusal::NoUser) => Ok(()),
                Err(refusal) => Err(refusal.to_string()),
            };
        }
        let machine = Arc::clone(&self.machine);
        let done = spawn_blocking(move || machine.power(action, force)).await;
        done.unwrap_or_else(|error| Err(error.to_string()))
    }
}

async fn until(due: Option<Instant>) {
    match due {
        Some(due) => sleep_until(due).await,
        None => std::future::pending().await,
    }
}
