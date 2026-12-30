//! Lets several consoles share one history, in a PostgreSQL database that the school runs.
//!
//! What has been noted and done here waits on the disk until it has arrived there, also
//! after a restart. Nothing in the room ever waits for the database.

use std::{
    ops::Range,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use jiff::Timestamp;
use rw_cloud::{
    DatabaseError, DatabaseSettings, KeptSecret, Problem, Rights, SHARED_AT_ONCE, Secret,
    SharedAction, SharedHistory, SharedNote, SharedPc,
};
use rw_proto::PublicKey;
use rw_store::{ActionRecord, CollectedNote, LoggedAction, Outcome, StoreError, Waiting};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{Notify, oneshot},
    task::spawn_blocking,
};

use crate::{
    ConsoleEvent, ConsoleHandle, KnownPc,
    console::{Shared, lock},
    feed::without_letters,
};

/// How often to look whether there is something new to send.
const LOOK: Duration = Duration::from_secs(30);
/// How long to wait after something went wrong. The last one goes for all that follow.
const PAUSES: [Duration; 5] = [
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(2 * 60),
    Duration::from_secs(10 * 60),
    Duration::from_secs(30 * 60),
];
/// How often old entries are deleted there.
const TIDY_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const DAY: i64 = 24 * 60 * 60 * 1000;

/// Which database several consoles share, if any.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistorySettings {
    pub is_on: bool,
    pub database: DatabaseSettings,
    /// After so many days this console deletes there what comes from it and its PCs. Zero
    /// means never.
    pub keep_days: u16,
    /// Notes from before this moment still have to be deleted there, in milliseconds since
    /// 1970.
    pub forget_before: Option<i64>,
}

impl Default for HistorySettings {
    fn default() -> Self {
        let database = DatabaseSettings::default();
        Self { is_on: false, database, keep_days: 365, forget_before: None }
    }
}

/// How things stand with the shared history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryState {
    /// How many notes and actions aren't there yet.
    pub waiting: u64,
    /// When the last of them arrived.
    pub arrived: Option<Timestamp>,
    pub problem: Option<String>,
    /// When it is tried again.
    pub again: Option<Timestamp>,
    /// What the account may do there, once that is known.
    pub rights: Option<Rights>,
}

/// Whether the files know if something has to wait for the shared history.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Files {
    Know,
    /// It still has to be looked up.
    MayKnow,
    /// Another database has nothing yet, so everything has to go there.
    BeginAnew,
}

struct Desk {
    settings: HistorySettings,
    secret: KeptSecret,
    state: HistoryState,
    /// Counts the changes, so that a late answer isn't taken for one about the new place.
    change: u64,
    files: Files,
    /// Nothing is tried before.
    pause: Option<Instant>,
    failures: u32,
    /// What the PCs are called there.
    named: Vec<SharedPc>,
    /// When old entries were deleted last.
    tidied: Option<Instant>,
    /// How many entries go at once. If one of them isn't taken, it is found this way.
    most: usize,
}

pub(crate) struct HistoryDesk {
    desk: Mutex<Desk>,
    /// Says that there may be something to do.
    look: Arc<Notify>,
}

impl HistoryDesk {
    pub(crate) fn new(settings: HistorySettings) -> Self {
        let desk = Desk {
            settings,
            secret: KeptSecret::default(),
            state: HistoryState::default(),
            change: 0,
            files: Files::MayKnow,
            pause: None,
            failures: 0,
            named: Vec::new(),
            tidied: None,
            most: SHARED_AT_ONCE,
        };
        Self { desk: Mutex::new(desk), look: Arc::default() }
    }
}

impl Desk {
    fn start_over(&mut self) {
        self.change += 1;
        (self.pause, self.failures, self.most) = (None, 0, SHARED_AT_ONCE);
        self.named.clear();
        self.tidied = None;
        (self.state.problem, self.state.again) = (None, None);
    }

    fn wait_a_while(&mut self, problem: String) {
        self.failures += 1;
        let pause = PAUSES[(self.failures as usize - 1).min(PAUSES.len() - 1)];
        self.pause = Some(Instant::now() + pause);
        self.state.again = Timestamp::now().checked_add(pause).ok();
        self.state.problem = Some(problem);
    }
}

fn named(pc: &KnownPc) -> SharedPc {
    SharedPc {
        pc: pc.key,
        name: pc.name.clone(),
        desk: pc.label().to_owned(),
        room: pc.group.join(" / "),
    }
}

fn shared_action((number, action): &(u32, LoggedAction)) -> SharedAction {
    let ActionRecord { actor, target, action: name, detail, outcome } =
        without_letters(action.record.clone());
    SharedAction {
        at: action.at.as_millisecond(),
        number: *number,
        teacher: actor,
        target,
        action: name,
        detail,
        refused: match outcome {
            Outcome::Done => None,
            Outcome::Refused(reason) => Some(reason),
        },
    }
}

fn logged(action: SharedAction) -> LoggedAction {
    LoggedAction {
        at: Timestamp::from_millisecond(action.at).unwrap_or(Timestamp::UNIX_EPOCH),
        record: ActionRecord {
            actor: action.teacher,
            target: action.target,
            action: action.action,
            detail: action.detail,
            outcome: action.refused.map_or(Outcome::Done, Outcome::Refused),
        },
    }
}

/// Everything that has to be done at the database this time. It holds none of our files,
/// so nobody has to wait for it when the console closes.
struct Errand {
    change: u64,
    database: DatabaseSettings,
    secret: Secret,
    console: PublicKey,
    pcs: Vec<PublicKey>,
    /// What the PCs are called, if that is news.
    names: Option<Vec<SharedPc>>,
    notes: Option<Waiting<SharedNote>>,
    actions: Option<Waiting<SharedAction>>,
    /// Notes from before this moment have to go.
    forget: Option<i64>,
    /// And so does everything from before this one, because it is old.
    tidy: Option<i64>,
}

/// What became of it.
#[derive(Default)]
struct Done {
    rights: Option<Rights>,
    names: bool,
    /// Up to which number they have arrived.
    notes: Option<u64>,
    actions: Option<u64>,
    forgotten: bool,
    tidied: bool,
    error: Option<DatabaseError>,
}

impl Errand {
    /// Works on a thread that nobody waits for when the console closes. The connection
    /// comes back if it can be used again.
    async fn run(self, line: Option<SharedHistory>) -> (Self, Option<SharedHistory>, Done) {
        let (tell, told) = oneshot::channel();
        let (change, database) = (self.change, self.database.clone());
        let started = thread::Builder::new().name("rw-history".into()).spawn(move || {
            let mut done = Done::default();
            let mut line = line;
            done.error = self.work(&mut line, &mut done).err();
            if done.error.is_some() {
                line = None;
            }
            let _ = tell.send((self, line, done));
        });
        if let Err(error) = &started {
            tracing::error!(%error, "there is no thread for the shared history");
        }
        told.await.unwrap_or_else(|_| {
            let nothing = Self {
                change,
                database,
                secret: Secret::default(),
                console: PublicKey([0; 32]),
                pcs: Vec::new(),
                names: None,
                notes: None,
                actions: None,
                forget: None,
                tidy: None,
            };
            let done = Done { error: Some(DatabaseError::BrokeOff), ..Done::default() };
            (nothing, None, done)
        })
    }

    fn work(&self, line: &mut Option<SharedHistory>, done: &mut Done) -> Result<(), DatabaseError> {
        let history = match line {
            Some(history) => history,
            None => {
                let history = line.insert(SharedHistory::open(&self.database, &self.secret)?);
                done.rights = Some(history.rights()?);
                history
            }
        };
        if let Some(names) = &self.names {
            history.tell_pcs(names)?;
            done.names = true;
        }
        if let Some(waiting) = &self.notes {
            history.add_notes(&waiting.entries)?;
            done.notes = Some(waiting.until);
        }
        if let Some(waiting) = &self.actions {
            history.add_actions(&self.console, &waiting.entries)?;
            done.actions = Some(waiting.until);
        }
        // Last, so that nothing keeps new things from going there.
        if let Some(before) = self.forget {
            history.forget_notes(&self.pcs, before)?;
            done.forgotten = true;
        }
        if let Some(before) = self.tidy {
            // An account that may only add something is a good choice, too.
            if history.rights()?.delete {
                history.forget_notes(&self.pcs, before)?;
                history.forget_actions(&self.console, before)?;
            }
            done.tidied = true;
        }
        Ok(())
    }
}

impl Shared {
    /// Sends what is new to the shared history until the console closes.
    pub(crate) fn keep_history(self: &Arc<Self>) {
        let (weak, look) = (Arc::downgrade(self), Arc::clone(&self.history.look));
        self.runtime.spawn(async move {
            // A connection, and the change after which it was made.
            let mut line: Option<(u64, SharedHistory)> = None;
            loop {
                let errand = {
                    let Some(shared) = weak.upgrade().filter(|shared| !shared.is_closing()) else {
                        return;
                    };
                    shared.next_errand().await
                };
                let Some(errand) = errand else {
                    // Nobody keeps a connection open for nothing.
                    line = None;
                    let _ = tokio::time::timeout(LOOK, look.notified()).await;
                    continue;
                };
                // After another one, it may lead to the wrong database.
                let usable = line.take().filter(|(change, _)| *change == errand.change);
                let (errand, back, done) = errand.run(usable.map(|(_, line)| line)).await;
                line = back.map(|line| (errand.change, line));
                let Some(shared) = weak.upgrade() else { return };
                shared.errand_done(errand, done).await;
            }
        });
    }

    /// Has the files keep what still has to go to the shared history, or not any more.
    async fn have_files_wait(&self) -> Result<(), StoreError> {
        let (is_on, files, change) = {
            let desk = lock(&self.history.desk);
            (desk.settings.is_on, desk.files, desk.change)
        };
        if files == Files::Know {
            return Ok(());
        }
        let (notes, log) = (self.usage.history().clone(), self.log.log().clone());
        let work = move || {
            if files == Files::BeginAnew {
                notes.share(false)?;
                log.share(false)?;
            }
            notes.share(is_on)?;
            log.share(is_on)?;
            Ok::<_, StoreError>(())
        };
        if let Ok(result) = spawn_blocking(work).await {
            result?;
            let mut desk = lock(&self.history.desk);
            if desk.change == change {
                desk.files = Files::Know;
            }
        }
        Ok(())
    }

    /// What has to be done next, or `None` if that is nothing.
    async fn next_errand(&self) -> Option<Errand> {
        if let Err(error) = self.have_files_wait().await {
            tracing::error!(%error, "the files can't keep what has to be shared");
            let problem = format!("this PC can't get ready for it: {error}");
            self.history_failed(problem);
            return None;
        }
        let (most, change) = {
            let desk = lock(&self.history.desk);
            if !desk.settings.is_on {
                return None;
            }
            let has_time = desk.pause.is_none_or(|pause| Instant::now() >= pause);
            // Until then it's only counted what waits.
            (if has_time { desk.most } else { 0 }, desk.change)
        };
        let (notes, log) = (self.usage.history().clone(), self.log.log().clone());
        let read = spawn_blocking(move || {
            let waiting = notes.count_to_share()? + log.count_to_share()?;
            Ok::<_, StoreError>((notes.to_share(most)?, log.to_share(most)?, waiting))
        });
        let (notes, actions, waiting) = match read.await.ok()? {
            Ok(read) => read,
            Err(error) => {
                tracing::error!(%error, "what has to be shared can't be read");
                self.history_failed(format!("this PC can't read what has to go there: {error}"));
                return None;
            }
        };
        let names: Vec<SharedPc> = self.settings().pcs.iter().map(named).collect();
        let console = self.identity.public();

        let mut desk = lock(&self.history.desk);
        if desk.change != change {
            // It looks again right away.
            self.history.look.notify_one();
            return None;
        }
        desk.state.waiting = waiting;
        if most == 0 {
            return None;
        }
        let secret = desk.secret.for_purpose(&desk.settings.database.purpose());
        if secret.is_empty() {
            let had_problem = desk.state.problem.is_some();
            desk.state.problem = Some(in_words(&Problem::NoSecret.into()));
            drop(desk);
            if !had_problem {
                self.emit(ConsoleEvent::HistoryChanged);
            }
            return None;
        }
        let keep = i64::from(desk.settings.keep_days) * DAY;
        let is_time = desk.tidied.is_none_or(|tidied| tidied.elapsed() >= TIDY_EVERY);
        let errand = Errand {
            change,
            database: desk.settings.database.clone(),
            secret,
            console,
            pcs: names.iter().map(|named| named.pc).collect(),
            names: (names != desk.named).then_some(names),
            notes: notes.map(|Waiting { until, entries }| Waiting {
                until,
                entries: entries
                    .into_iter()
                    .map(|(number, CollectedNote { pc, note })| SharedNote { pc, number, note })
                    .collect(),
            }),
            actions: actions.map(|Waiting { until, entries }| Waiting {
                until,
                entries: entries.iter().map(shared_action).collect(),
            }),
            forget: desk.settings.forget_before,
            tidy: (is_time && keep > 0).then(|| Timestamp::now().as_millisecond() - keep),
        };
        let has_work = errand.names.is_some()
            || errand.notes.is_some()
            || errand.actions.is_some()
            || errand.forget.is_some()
            || errand.tidy.is_some();
        has_work.then_some(errand)
    }

    fn history_failed(&self, problem: String) {
        lock(&self.history.desk).wait_a_while(problem);
        self.emit(ConsoleEvent::HistoryChanged);
    }

    async fn errand_done(&self, errand: Errand, done: Done) {
        if lock(&self.history.desk).change != errand.change {
            return;
        }
        let (notes, log) = (self.usage.history().clone(), self.log.log().clone());
        // Which entry isn't taken, if that is what went wrong.
        let is_odd = done.error.as_ref().is_some_and(DatabaseError::is_about_the_data);
        let (mut notes_until, mut actions_until) = (done.notes, done.actions);
        let mut odd = None;
        if is_odd {
            let refused = match (&errand.notes, &errand.actions) {
                (Some(it), _) if done.notes.is_none() => {
                    Some((it.entries.len(), it.until, &mut notes_until))
                }
                (_, Some(it)) if done.actions.is_none() => {
                    Some((it.entries.len(), it.until, &mut actions_until))
                }
                _ => None,
            };
            if let Some((count, until, arrived)) = refused {
                if count <= 1 {
                    tracing::error!(error = ?done.error, "the shared history does without this");
                    *arrived = Some(until);
                }
                odd = Some(count);
            }
        }
        let written = spawn_blocking(move || {
            notes_until.map_or(Ok(()), |until| notes.shared(until))?;
            actions_until.map_or(Ok(()), |until| log.shared(until))?;
            Ok::<_, StoreError>(notes.count_to_share()? + log.count_to_share()?)
        });
        let written = match written.await {
            Ok(written) => written,
            Err(_) => return,
        };
        if done.forgotten {
            let changed = self.change(|settings| {
                if settings.history.forget_before == errand.forget {
                    settings.history.forget_before = None;
                }
            });
            if let Err(error) = changed {
                tracing::error!(%error, "it can't be noted that the notes are deleted");
            }
        }

        let is_news = {
            let mut desk = lock(&self.history.desk);
            // Somebody may have changed something while this was written down.
            if desk.change != errand.change {
                return;
            }
            let before = (desk.state.problem.clone(), desk.state.rights);
            if done.forgotten && desk.settings.forget_before == errand.forget {
                desk.settings.forget_before = None;
            }
            if done.rights.is_some() {
                desk.state.rights = done.rights;
            }
            if done.names {
                desk.named = errand.names.unwrap_or_default();
            }
            if done.tidied {
                desk.tidied = Some(Instant::now());
            }
            match (written, &done.error) {
                (Err(error), _) => {
                    tracing::error!(%error, "it can't be noted what is in the shared history");
                    desk.wait_a_while(format!("this PC can't note what has arrived: {error}"));
                }
                (Ok(waiting), Some(error)) => {
                    desk.state.waiting = waiting;
                    if let Some(count) = odd {
                        desk.most = if count > 1 { count / 2 } else { SHARED_AT_ONCE };
                    } else {
                        tracing::warn!(%error, "the shared history isn't up to date");
                        desk.wait_a_while(in_words(error));
                    }
                }
                (Ok(waiting), None) => {
                    desk.state.waiting = waiting;
                    desk.state.arrived = Some(Timestamp::now());
                    (desk.state.problem, desk.state.again) = (None, None);
                    (desk.pause, desk.failures) = (None, 0);
                    desk.most = (desk.most * 2).min(SHARED_AT_ONCE);
                }
            }
            before != (desk.state.problem.clone(), desk.state.rights)
        };
        if is_news {
            self.emit(ConsoleEvent::HistoryChanged);
        }
    }

    /// Notes that were deleted here have to be deleted there as well.
    pub(crate) fn forget_shared_usage(&self) -> Result<(), StoreError> {
        if !lock(&self.history.desk).settings.is_on {
            return Ok(());
        }
        let now = Some(Timestamp::now().as_millisecond());
        self.change(|settings| settings.history.forget_before = now)?;
        lock(&self.history.desk).settings.forget_before = now;
        self.history.look.notify_one();
        Ok(())
    }
}

fn in_words(error: &DatabaseError) -> String {
    error.to_string().trim_end_matches('.').to_owned()
}

/// Asks the database something on a thread that nobody waits for when the console closes.
async fn ask<T: Send + 'static>(
    question: impl FnOnce() -> Result<T, DatabaseError> + Send + 'static,
) -> Result<T, DatabaseError> {
    let (tell, told) = oneshot::channel();
    let work = move || {
        let _ = tell.send(question());
    };
    if let Err(error) = thread::Builder::new().name("rw-history".into()).spawn(work) {
        tracing::error!(%error, "there is no thread for the shared history");
    }
    told.await.unwrap_or(Err(DatabaseError::BrokeOff))
}

impl ConsoleHandle {
    /// Changes which history is shared, or stops sharing it. Without a new secret, the old
    /// one stays if it is still for the same account at the same server. Returns what has
    /// to be kept.
    pub fn set_history(
        &self,
        mut settings: HistorySettings,
        secret: Option<Secret>,
    ) -> Result<KeptSecret, StoreError> {
        settings.database.tidy();
        let history = &self.shared.history;
        let is_same = {
            let desk = lock(&history.desk);
            let (old, new) = (&desk.settings, &settings);
            let place = |settings: &HistorySettings| {
                let DatabaseSettings { address, database, .. } = settings.database.clone();
                (address, database)
            };
            old.is_on == new.is_on && place(old) == place(new)
        };
        self.shared.change(|all| {
            settings.forget_before = all.history.forget_before.filter(|_| is_same);
            all.history = settings.clone();
        })?;
        let kept = {
            let mut desk = lock(&history.desk);
            let purpose = settings.database.purpose();
            let secret = secret.unwrap_or_else(|| desk.secret.for_purpose(&purpose));
            desk.start_over();
            desk.secret = KeptSecret { purpose, secret };
            if !is_same {
                desk.files = Files::BeginAnew;
                desk.state = HistoryState::default();
            }
            desk.settings = settings;
            desk.secret.clone()
        };
        history.look.notify_one();
        self.shared.emit(ConsoleEvent::HistoryChanged);
        Ok(kept)
    }

    /// Hands over the secret that was kept since the last time.
    pub fn set_history_secret(&self, secret: KeptSecret) {
        let mut desk = lock(&self.shared.history.desk);
        desk.secret = secret;
        desk.start_over();
        self.shared.history.look.notify_one();
    }

    /// Whether there is a secret for this account at this server.
    pub fn has_history_secret(&self, database: &DatabaseSettings) -> bool {
        let desk = lock(&self.shared.history.desk);
        !desk.secret.for_purpose(&database.purpose()).is_empty()
    }

    /// Sends what is waiting right now, also after something went wrong.
    pub fn share_history_now(&self) {
        let mut desk = lock(&self.shared.history.desk);
        (desk.pause, desk.failures) = (None, 0);
        drop(desk);
        self.shared.history.look.notify_one();
    }

    /// How things stand with the shared history.
    pub fn history(&self) -> HistoryState {
        lock(&self.shared.history.desk).state.clone()
    }

    /// Connects to see whether the settings are right, and makes the tables if there are
    /// none. Tells what the account may do there.
    pub fn try_history(
        &self,
        database: &DatabaseSettings,
        secret: Option<Secret>,
    ) -> impl Future<Output = Result<Rights, DatabaseError>> + Send + use<> {
        let mut database = database.clone();
        database.tidy();
        let kept = lock(&self.shared.history.desk).secret.for_purpose(&database.purpose());
        let secret = secret.unwrap_or(kept);
        async move {
            database.check()?;
            if secret.is_empty() {
                return Err(Problem::NoSecret.into());
            }
            ask(move || SharedHistory::open(&database, &secret)?.rights()).await
        }
    }

    /// Whether there is a shared history that may be read from here, as far as is known.
    pub fn may_read_history(&self) -> bool {
        let desk = lock(&self.shared.history.desk);
        desk.settings.is_on && desk.state.rights.is_none_or(|rights| rights.read)
    }

    fn shared_place(&self) -> (DatabaseSettings, Secret) {
        let desk = lock(&self.shared.history.desk);
        let database = desk.settings.database.clone();
        let secret = desk.secret.for_purpose(&database.purpose());
        (database, secret)
    }

    /// Reads every note of every console from this time, in milliseconds since 1970, the
    /// oldest first. Whatever collects them can begin with what the PCs are called.
    pub fn read_shared_usage<R, B, T>(
        &self,
        time: Range<i64>,
        begin: B,
        mut take: T,
    ) -> impl Future<Output = Result<R, String>> + Send + use<R, B, T>
    where
        R: Send + 'static,
        B: FnOnce(Vec<SharedPc>) -> R + Send + 'static,
        T: FnMut(&mut R, CollectedNote) + Send + 'static,
    {
        let (database, secret) = self.shared_place();
        let read = move || {
            let mut history = SharedHistory::open(&database, &secret)?;
            let mut result = begin(history.pcs()?);
            history.each_note(time, |pc, note| take(&mut result, CollectedNote { pc, note }))?;
            Ok(result)
        };
        async { ask(read).await.map_err(|error| in_words(&error)) }
    }

    /// What was done at every console in this time, the latest first.
    pub fn read_shared_actions(
        &self,
        time: Range<i64>,
        most: usize,
    ) -> impl Future<Output = Result<Vec<LoggedAction>, String>> + Send + use<> {
        let (database, secret) = self.shared_place();
        let read = move || SharedHistory::open(&database, &secret)?.actions(time, most);
        async {
            let actions = ask(read).await.map_err(|error| in_words(&error))?;
            Ok(actions.into_iter().map(logged).collect())
        }
    }
}
