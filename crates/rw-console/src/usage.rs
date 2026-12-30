//! Notes about how PCs are used, on their way from the PCs to the reports.
//!
//! An administrator decides once what every PC notes. PCs that are away hear of it when
//! they come back. Their notes are collected here every few minutes, so that a report
//! doesn't have to wait for a PC that is switched off.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use jiff::Timestamp;
use rw_proto::{Command, PublicKey, Reply, Role, UsageCommand, UsageSettings, UsageState};
use rw_store::{CollectedNote, StoreError, UsageHistory};
use serde::{Deserialize, Serialize};
use tokio::task::spawn_blocking;

use crate::{
    ConsoleEvent, ConsoleHandle, RequestError,
    console::{Shared, lock},
    session::Session,
};

const COLLECT_EVERY: Duration = Duration::from_secs(5 * 60);
const DAY: i64 = 24 * 60 * 60 * 1000;

/// What this console wants to know about how PCs are used.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportSettings {
    /// What every PC notes, or `None` if nobody here has ever decided about that.
    pub notes: Option<UsageSettings>,
    /// After so many days notes are deleted here.
    pub keep_days: u16,
    /// PCs that haven't heard of the latest decision yet.
    pub waiting: Vec<PublicKey>,
    /// PCs that still have to delete their notes.
    pub to_forget: Vec<PublicKey>,
}

impl Default for ReportSettings {
    fn default() -> Self {
        Self { notes: None, keep_days: 90, waiting: Vec::new(), to_forget: Vec::new() }
    }
}

/// What the core knows about notes.
pub(crate) struct UsageDesk {
    history: UsageHistory,
    states: Mutex<HashMap<PublicKey, UsageState>>,
    /// PCs whose notes are being read right now.
    reading: Mutex<HashSet<PublicKey>>,
}

impl UsageDesk {
    pub(crate) fn open(path: &Path) -> Result<Self, StoreError> {
        let history = UsageHistory::open(path)?;
        Ok(Self { history, states: Mutex::default(), reading: Mutex::default() })
    }

    pub(crate) fn forget(&self, pc: &PublicKey) {
        lock(&self.states).remove(pc);
    }

    pub(crate) fn history(&self) -> &UsageHistory {
        &self.history
    }
}

impl Shared {
    /// Collects notes until the console closes.
    pub(crate) fn keep_usage(self: &Arc<Self>) {
        let shared = Arc::downgrade(self);
        self.runtime.spawn(async move {
            loop {
                let Some(shared) = shared.upgrade().filter(|shared| !shared.is_closing()) else {
                    return;
                };
                shared.tidy_usage().await;
                shared.collect_usage();
                drop(shared);
                tokio::time::sleep(COLLECT_EVERY).await;
            }
        });
    }

    async fn tidy_usage(&self) {
        let keep_days = self.settings().reports.keep_days;
        let end = Timestamp::now().as_millisecond() - i64::from(keep_days) * DAY;
        let history = self.usage.history.clone();
        let deleted = spawn_blocking(move || history.delete_before(end)).await;
        if let Ok(Err(error)) = deleted {
            tracing::error!(%error, "old notes can't be deleted");
        }
    }

    /// Reads whatever is new from every PC.
    fn collect_usage(self: &Arc<Self>) {
        let connected: Vec<PublicKey> = self.sessions().keys().copied().collect();
        for pc in connected {
            self.collect_usage_of(pc);
        }
    }

    fn collect_usage_of(self: &Arc<Self>, pc: PublicKey) {
        let Some(session) = self.sessions().get(&pc).cloned() else { return };
        let may_read = session.role().is_some_and(|role| role.allows(Role::Teacher));
        if !may_read || !lock(&self.usage.reading).insert(pc) {
            return;
        }
        let shared = Arc::clone(self);
        self.runtime.spawn(async move {
            if let Err(error) = shared.read_notes(&session, pc).await {
                tracing::warn!(?pc, error, "notes could not be collected");
            }
            lock(&shared.usage.reading).remove(&pc);
        });
    }

    async fn read_notes(self: &Arc<Self>, session: &Session, pc: PublicKey) -> Result<(), String> {
        let mut is_news = false;
        let result = loop {
            let history = self.usage.history.clone();
            let until = spawn_blocking(move || history.read_until(&pc)).await;
            let (log, after) = match until {
                Ok(Ok(until)) => until,
                Ok(Err(error)) => break Err(error.to_string()),
                Err(error) => break Err(error.to_string()),
            };
            let command = Command::Usage(UsageCommand::Read { log, after });
            let answer = session.finish(self, session.submit(&command)).await;
            let page = match answer {
                Ok(Reply::Usage(page)) => page,
                Ok(_) => break Err("the PC answered something else".to_owned()),
                // It is asked again when it's back.
                Err(RequestError::Offline) => break Ok(()),
                Err(error) => break Err(error.to_string()),
            };
            // One that has nothing new needn't be written down either.
            if page.notes.is_empty() && (page.log, page.last) == (log, after) {
                break Ok(());
            }
            let has_more = page.has_more && !page.notes.is_empty();
            is_news |= !page.notes.is_empty();
            let history = self.usage.history.clone();
            match spawn_blocking(move || history.add(&pc, &page)).await {
                Ok(Ok(())) if has_more => {}
                Ok(Ok(())) => break Ok(()),
                Ok(Err(error)) => break Err(error.to_string()),
                Err(error) => break Err(error.to_string()),
            }
        };
        if is_news {
            self.emit(ConsoleEvent::UsageChanged);
        }
        result
    }

    /// Takes in how things stand with the notes of a PC. That comes with every
    /// connection and after every change.
    pub(crate) fn heard_about_usage(self: &Arc<Self>, pc: PublicKey, state: UsageState) {
        let is_first = lock(&self.usage.states).insert(pc, state).is_none();
        self.emit(ConsoleEvent::UsageChanged);
        if is_first {
            self.collect_usage_of(pc);
        }
    }

    /// Tells a PC what it notes and that it has to delete its notes, if it hasn't heard
    /// of that yet.
    pub(crate) fn ask_for_usage(self: &Arc<Self>, pc: &PublicKey) {
        let (notes, forget) = {
            let ReportSettings { notes, waiting, to_forget, .. } = &self.settings().reports;
            (notes.filter(|_| waiting.contains(pc)), to_forget.contains(pc))
        };
        let Some(session) = self.sessions().get(pc).cloned() else { return };
        // It would refuse. Perhaps it is enrolled anew one day, and then it hears of it.
        if session.role() != Some(Role::Admin) {
            return;
        }
        let forget = forget.then_some(UsageCommand::Forget);
        let configure = notes.map(UsageCommand::Configure);
        for wish in forget.into_iter().chain(configure) {
            let command = Command::Usage(wish);
            let submitted = session.submit(&command);
            let (shared, session, pc) = (Arc::clone(self), session.clone(), *pc);
            self.runtime.spawn(async move {
                let result = session.finish(&shared, submitted).await;
                if matches!(result, Err(RequestError::Offline | RequestError::TimedOut)) {
                    return;
                }
                shared.heard(&pc, &wish);
                if let Err(error) = result {
                    let (action, reason) = (command.audit_name(), error.to_string());
                    shared.emit(ConsoleEvent::Failed { pc, action, reason });
                }
            });
        }
    }

    /// Nobody has to tell this PC again, unless somebody has decided anew by now.
    fn heard(&self, pc: &PublicKey, wish: &UsageCommand) {
        let changed = self.change(|settings| {
            let ReportSettings { notes, waiting, to_forget, .. } = &mut settings.reports;
            match wish {
                UsageCommand::Configure(told) if *notes == Some(*told) => {
                    waiting.retain(|waiting| waiting != pc);
                }
                UsageCommand::Forget => to_forget.retain(|waiting| waiting != pc),
                UsageCommand::Configure(_) | UsageCommand::Read { .. } => {}
            }
        });
        if let Err(error) = changed {
            tracing::error!(%error, "what a PC has heard could not be saved");
        }
        // The PC may have told how things stand before this was written down.
        self.emit(ConsoleEvent::UsageChanged);
    }
}

impl ConsoleHandle {
    /// Has every PC note this much from now on, and keeps what they note for so many
    /// days here. It works only on PCs where this console may do everything.
    pub fn set_usage(&self, notes: UsageSettings, keep_days: u16) -> Result<(), StoreError> {
        let shared = &self.shared;
        shared.change(|settings| {
            settings.reports.keep_days = keep_days;
            if settings.reports.notes != Some(notes) {
                settings.reports.notes = Some(notes);
                settings.reports.waiting = settings.pcs.iter().map(|pc| pc.key).collect();
            }
        })?;
        let connected: Vec<PublicKey> = shared.sessions().keys().copied().collect();
        for pc in &connected {
            shared.ask_for_usage(pc);
        }
        let shared = Arc::clone(shared);
        self.shared.runtime.spawn(async move { shared.tidy_usage().await });
        Ok(())
    }

    /// What a PC notes, as far as it has told since this console started.
    pub fn usage_state(&self, pc: &PublicKey) -> Option<UsageState> {
        lock(&self.shared.usage.states).get(pc).cloned()
    }

    /// Whether there is any note at all.
    pub fn has_usage(&self) -> bool {
        self.shared.usage.history.oldest().is_ok_and(|oldest| oldest.is_some())
    }

    /// Reads what is new right away. [`ConsoleEvent::UsageChanged`] tells when some has
    /// arrived.
    pub fn collect_usage(&self) {
        self.shared.collect_usage();
    }

    /// Hands over every note from this time, in milliseconds since 1970, the oldest
    /// first. It takes a while if there are many.
    pub fn read_usage(
        &self,
        time: Range<i64>,
        take: impl FnMut(CollectedNote),
    ) -> Result<(), StoreError> {
        self.shared.usage.history.each(time, take)
    }

    /// Deletes every note here, and on the PCs as soon as they hear of it. They go on
    /// keeping new ones. In a shared history, the notes of these PCs go as well.
    pub fn forget_usage(&self) -> Result<(), StoreError> {
        let shared = &self.shared;
        // First, so that nothing comes back from a PC in the meantime.
        shared.change(|settings| {
            settings.reports.to_forget = settings.pcs.iter().map(|pc| pc.key).collect();
        })?;
        shared.usage.history.delete_all()?;
        shared.forget_shared_usage()?;
        let connected: Vec<PublicKey> = shared.sessions().keys().copied().collect();
        for pc in &connected {
            shared.ask_for_usage(pc);
        }
        shared.emit(ConsoleEvent::UsageChanged);
        Ok(())
    }
}
