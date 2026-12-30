//! Keeps notes about how this PC is used, once an administrator has asked for that.
//!
//! Like the rules, that belongs to the PC and not to a connection. The student is told
//! when it begins and can look up what is noted at any time.

use std::{
    hash::{BuildHasher, RandomState},
    path::Path,
    sync::Arc,
    time::Duration,
};

use rw_proto::{Refusal, Reply, SiteDetail, UsageCommand, UsageNote, UsageSettings, UsageState};
use rw_store::{SettingsFile, StoreError, UsageLog};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::spawn_blocking,
    time::{Instant, sleep_until},
};

use crate::{
    DeskHandle, Machine, NotesShown,
    desk::{Answering, Running},
    logbook::Logbook,
    tally::{At, Glance, Tally},
};

const COUNT_EVERY: Duration = Duration::from_secs(5);
/// How often old notes are deleted.
const TIDY_EVERY: Duration = Duration::from_secs(60 * 60);
/// Whoever asks gets notes that are at most this old, in milliseconds. Shorter ones
/// would only fill the log.
const FRESH_ENOUGH: i64 = 60 * 1000;
const DAY: i64 = 24 * 60 * 60 * 1000;

struct Errand {
    from: String,
    command: UsageCommand,
    reply: Answering,
}

#[derive(Clone)]
pub(crate) struct NotekeeperHandle {
    errands: mpsc::Sender<Errand>,
    state: watch::Receiver<UsageState>,
}

impl NotekeeperHandle {
    pub(crate) async fn start_command(
        &self,
        from: String,
        command: UsageCommand,
    ) -> Result<Running, Refusal> {
        let (reply, answer) = oneshot::channel();
        let sent = self.errands.send(Errand { from, command, reply }).await;
        sent.map_err(|_| Refusal::Failed("this PC's service is stopping".into()))?;
        Ok(Running(answer))
    }

    pub(crate) fn state(&self) -> watch::Receiver<UsageState> {
        self.state.clone()
    }
}

/// What is kept on disk about the notes themselves.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Wishes {
    /// Who wanted it.
    by: String,
    settings: UsageSettings,
}

/// What the enrolment of this PC says about its notes.
pub(crate) struct Allowed {
    /// The most that may be noted about websites.
    pub(crate) most: SiteDetail,
    /// Who can read the notes.
    pub(crate) readers: Vec<String>,
}

pub(crate) struct Notekeeper {
    machine: Arc<dyn Machine>,
    desk: DeskHandle,
    allowed: Allowed,
    file: SettingsFile<Wishes>,
    wishes: Wishes,
    /// `None` if it can't be opened.
    log: Option<UsageLog>,
    problem: Option<String>,
    tally: Tally,
    state: watch::Sender<UsageState>,
    own_door: mpsc::Sender<Glance>,
    /// Whoever stops this PC's service waits for everyone who holds this, and then the
    /// notes are on disk.
    _logbook: Arc<Logbook>,
}

impl Notekeeper {
    /// Starts it with what is in this folder. It stops when every handle is gone.
    pub(crate) fn start(
        folder: &Path,
        machine: Arc<dyn Machine>,
        desk: DeskHandle,
        allowed: Allowed,
        logbook: Arc<Logbook>,
    ) -> NotekeeperHandle {
        let file = SettingsFile::<Wishes>::new(folder.join("usage.toml"));
        let (wishes, cant_read) = match file.load() {
            Ok(loaded) => (loaded.value, None),
            Err(error) => {
                let problem = format!("What to note can't be read, so nothing is noted: {error}");
                (Wishes::default(), Some(problem))
            }
        };
        let (log, last, cant_open) = match open(&folder.join("usage.redb")) {
            Ok((log, last)) => (Some(log), last, None),
            Err(error) => (None, None, Some(format!("The notes can't be opened: {error}"))),
        };
        let problem = cant_open.or(cant_read);
        if let Some(problem) = &problem {
            tracing::error!(problem, "notes about how this PC is used");
        }
        let (errands, inbox) = mpsc::channel(16);
        let (own_door, glances) = mpsc::channel(16);
        let (publish, state) = watch::channel(UsageState::default());
        let what = wishes.settings.within(allowed.most);
        let tally = Tally::new(what, last.as_ref(), machine.clock().into());
        let keeper = Self {
            machine,
            desk,
            allowed,
            file,
            wishes,
            log,
            problem,
            tally,
            state: publish,
            own_door,
            _logbook: logbook,
        };
        keeper.publish();
        tokio::spawn(keeper.work(inbox, glances));
        NotekeeperHandle { errands, state }
    }

    /// What is noted, as things are.
    fn settings(&self) -> UsageSettings {
        match self.log {
            Some(_) => self.wishes.settings.within(self.allowed.most),
            None => UsageSettings::default(),
        }
    }

    fn now(&self) -> At {
        self.machine.clock().into()
    }

    async fn work(
        mut self,
        mut inbox: mpsc::Receiver<Errand>,
        mut glances: mpsc::Receiver<Glance>,
    ) {
        self.tell_desk().await;
        let mut status = self.desk.status();
        let mut count_at = Instant::now();
        let mut tidy_at = Instant::now();
        loop {
            let counts = self.settings().processes;
            tokio::select! {
                errand = inbox.recv() => match errand {
                    Some(errand) => self.take_on(errand).await,
                    None => break,
                },
                Some(glance) = glances.recv() => {
                    // Whoever has just left is no longer of interest.
                    let is_here = status.borrow().user.as_ref() == Some(&glance.user);
                    if is_here && !self.settings().is_off() {
                        let ready = self.tally.see(glance, self.now());
                        self.write(ready).await;
                    }
                }
                Ok(()) = status.changed() => {
                    if status.borrow_and_update().user.is_none() {
                        let ready = self.tally.left(self.now());
                        self.write(ready).await;
                    }
                }
                () = sleep_until(count_at), if counts => {
                    self.count().await;
                    count_at = Instant::now() + COUNT_EVERY;
                }
                () = sleep_until(tidy_at) => {
                    self.tidy().await;
                    tidy_at = Instant::now() + TIDY_EVERY;
                }
            }
        }
        let ready = self.tally.finish(self.now());
        self.write(ready).await;
    }

    async fn count(&mut self) {
        let Some(user) = self.desk.status().borrow().user.clone() else { return };
        let machine = Arc::clone(&self.machine);
        let processes = spawn_blocking(move || machine.processes()).await.unwrap_or_default();
        let ready = self.tally.count(&user, processes, self.now());
        self.write(ready).await;
    }

    async fn take_on(&mut self, errand: Errand) {
        let Errand { from, command, reply } = errand;
        let result = match command {
            UsageCommand::Configure(settings) => self.configure(from, settings).await,
            UsageCommand::Read { log, after } => self.read(log, after).await,
            UsageCommand::Forget => {
                self.tally.finish(self.now());
                self.in_log(|log| log.delete_all()).await.map(|_| Reply::Done)
            }
        };
        let _ = reply.send(result);
    }

    async fn configure(&mut self, by: String, settings: UsageSettings) -> Result<Reply, Refusal> {
        if !settings.is_valid() {
            return Err(Refusal::Unsupported);
        }
        if self.log.is_none() {
            let problem = self.problem.clone().unwrap_or_default();
            return Err(Refusal::Failed(problem));
        }
        let wishes = Wishes { by, settings };
        // Notes that would go on after a restart, although nobody wants them any more,
        // are worse than an error.
        self.file.save(&wishes).map_err(|error| Refusal::Failed(error.to_string()))?;
        let before = self.settings();
        self.wishes = wishes;
        self.problem = None;
        if self.settings() != before {
            let ready = self.tally.finish(self.now());
            self.write(ready).await;
            let last = self.in_log(|log| log.latest()).await.ok().flatten();
            self.tally = Tally::new(self.settings(), last.as_ref(), self.now());
            self.tidy().await;
        }
        // The student is told first, and only then the teachers.
        self.tell_desk().await;
        self.desk.catch_up().await;
        self.publish();
        Ok(Reply::Done)
    }

    async fn read(&mut self, log: u64, after: u64) -> Result<Reply, Refusal> {
        if self.tally.has_waited(FRESH_ENOUGH, self.now()) {
            let ready = self.tally.finish(self.now());
            self.write(ready).await;
        }
        self.in_log(move |own| own.after(log, after)).await.map(Reply::Usage)
    }

    async fn write(&mut self, notes: Vec<UsageNote>) {
        if notes.is_empty() {
            return;
        }
        let written = self.in_log(move |log| log.add(&notes)).await;
        let problem = written.err().map(|error| format!("The notes can't be kept: {error}"));
        if problem != self.problem {
            self.problem = problem;
            self.publish();
        }
    }

    /// Deletes what has been kept long enough, also if nothing new is noted.
    async fn tidy(&mut self) {
        let end = self.now().clock - i64::from(self.wishes.settings.keep_days) * DAY;
        if let Err(error) = self.in_log(move |log| log.delete_before(end)).await {
            tracing::warn!(%error, "old notes can't be deleted");
        }
    }

    /// Does something with the log that may take a moment.
    async fn in_log<T: Send + 'static>(
        &self,
        work: impl FnOnce(UsageLog) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, Refusal> {
        let failed = |error: &dyn std::fmt::Display| Refusal::Failed(error.to_string());
        let Some(log) = self.log.clone() else {
            return Err(failed(&self.problem.as_deref().unwrap_or("there are no notes")));
        };
        let done = spawn_blocking(move || work(log)).await.map_err(|error| failed(&error))?;
        done.map_err(|error| {
            tracing::error!(%error, "the notes about how this PC is used");
            failed(&error)
        })
    }

    fn publish(&self) {
        let state = UsageState {
            settings: self.settings(),
            most: self.allowed.most,
            problem: self.problem.clone(),
        };
        self.state.send_if_modified(|current| {
            let is_new = *current != state;
            if is_new {
                *current = state;
            }
            is_new
        });
    }

    async fn tell_desk(&self) {
        let settings = self.settings();
        let shown = (!settings.is_off()).then(|| NotesShown {
            from: self.wishes.by.clone(),
            settings,
            readers: self.allowed.readers.clone(),
        });
        self.desk.notes(shown, self.own_door.clone()).await;
    }
}

/// Makes a folder look as if a PC had been keeping these notes for a while. For made-up
/// PCs, before they are switched on.
pub fn leave_notes(
    folder: &Path,
    by: &str,
    settings: UsageSettings,
    notes: &[UsageNote],
) -> Result<(), StoreError> {
    let wishes = Wishes { by: by.to_owned(), settings };
    SettingsFile::new(folder.join("usage.toml")).save(&wishes)?;
    open(&folder.join("usage.redb"))?.0.add(notes)
}

fn open(path: &Path) -> Result<(UsageLog, Option<UsageNote>), StoreError> {
    // Only has to be another one than before, should the file ever get lost.
    let fresh = RandomState::new().hash_one(std::process::id()).max(1);
    let log = UsageLog::open(path, fresh)?;
    let last = log.latest()?;
    Ok((log, last))
}
