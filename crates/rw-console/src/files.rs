//! Files on their way to student PCs, and from there.
//!
//! Each PC has a task of its own. It waits while its PC is away, takes its turn, and
//! goes on where it stopped.

mod collect;
mod send;
mod throttle;

use std::{
    collections::{HashMap, HashSet},
    hash::{BuildHasher, Hasher, RandomState},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use jiff::Timestamp;
use rw_proto::{
    Command, PublicKey, Refusal, Reply, TransferId,
    files::{
        Afterwards, FileCommand, FileProblem, FileReply, FileStamp, FoundFile, IfThere, Location,
        MOST_FILES, MOST_PATH_TEXT, Search, first_of, safe_name, summary,
    },
};
use rw_store::{ActionRecord, Outcome, file_name, is_in_use};
use tokio::{
    sync::{OnceCell, Semaphore, watch},
    task::AbortHandle,
    time::{Instant, sleep},
};

pub use self::send::measure;
use self::{collect::Download, send::Load, throttle::Throttle};
use crate::{
    ConsoleEvent, ConsoleHandle, RequestError,
    console::Shared,
    session::{Answer, Session},
};

/// So many PCs of a transfer are served at the same time, and the others wait. That way
/// the first ones are done early, and not all of them at the very end.
const AT_ONCE: usize = 8;
/// So many messages are on their way to one PC, or the line would be idle until each
/// answer is back.
const AHEAD: usize = 4;
const MOST_TRANSFERS: usize = 100;
/// Progress is reported at most this often.
const PULSE: Duration = Duration::from_millis(100);
/// Between two attempts that got nowhere.
const PAUSE: Duration = Duration::from_millis(500);
const MOST_ATTEMPTS: u32 = 5;
const SOMEONE_ELSE: &str = "someone else is signed in there now";

/// Files and folders to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandOut {
    pub items: Vec<PathBuf>,
    pub to: Location,
    pub if_there: IfThere,
    pub then: Afterwards,
}

/// How collected files are kept apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sorting {
    /// A folder for each student, with the same folders inside as on their PC.
    #[default]
    Folders,
    /// All in one folder, with the student in front of each name.
    Together,
}

/// Files to collect from one PC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pickup {
    pub pc: PublicKey,
    /// Whose files they are, for people.
    pub label: String,
    /// Who was signed in when they were found, from [`SearchEnd::user`]. Nobody else's
    /// files end up under this label.
    pub user: String,
    pub files: Vec<FoundFile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Collection {
    pub from: Location,
    pub pickups: Vec<Pickup>,
    /// A folder on this PC.
    pub into: PathBuf,
    pub sorting: Sorting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    ToStudents,
    FromStudents,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferState {
    /// Others come first.
    Queued,
    /// The PC isn't connected, or nobody is signed in there. It goes on by itself.
    Away,
    Running,
    /// Perhaps with some problems.
    Done,
    Stopped,
    Failed(String),
}

impl TransferState {
    pub fn is_over(&self) -> bool {
        matches!(self, Self::Done | Self::Stopped | Self::Failed(_))
    }
}

/// How far it is with one PC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub pc: PublicKey,
    pub state: TransferState,
    /// Files that have arrived.
    pub files: usize,
    /// Files that were there already and were to stay.
    pub kept: usize,
    pub of_files: usize,
    pub bytes: u64,
    pub of_bytes: u64,
    pub problems: Vec<FileProblem>,
    /// It is over, and another try may get more done.
    pub can_retry: bool,
}

/// Files that were sent or collected together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub id: TransferId,
    pub direction: Direction,
    /// The files and folders, such as "Plan.docx and 2 more".
    pub title: String,
    /// The folder on the student PCs.
    pub place: Location,
    /// Where collected files are on this PC.
    pub folder: Option<PathBuf>,
    pub started: Timestamp,
    pub pcs: Vec<Progress>,
}

/// How a search ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchEnd {
    /// Whose files were looked at.
    pub user: String,
    /// Files and folders that couldn't be looked at.
    pub left_out: u32,
    /// There were more files than anyone could look through.
    pub is_cut: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Nobody else picks the same number.
fn new_id() -> TransferId {
    TransferId(RandomState::new().build_hasher().finish())
}

/// How many of these paths, from the first on, fit into one command.
fn fitting<'a>(paths: impl Iterator<Item = &'a str>) -> usize {
    let mut text = 0;
    let fits = paths.take(MOST_FILES).take_while(|path| {
        text += path.len();
        text <= MOST_PATH_TEXT
    });
    fits.count()
}

/// Says what went wrong with something on this PC.
fn explain(error: &io::Error, what: &str) -> String {
    match error.kind() {
        _ if is_in_use(error) => format!("{what} is open in a program on your PC"),
        ErrorKind::NotFound => format!("{what} can't be found on your PC"),
        ErrorKind::PermissionDenied => format!("you aren't allowed to use {what}"),
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "your PC has no room left".into(),
        _ => format!("{what}: {error}"),
    }
}

/// Everything about files that the whole console shares.
pub(crate) struct Moves {
    /// Oldest first.
    jobs: Mutex<Vec<Arc<Job>>>,
    throttle: Throttle,
    reported: Mutex<Option<Instant>>,
    /// Changes whenever a PC connects or someone signs in.
    arrivals: watch::Sender<()>,
}

impl Moves {
    pub(crate) fn new(speed_limit: Option<u64>) -> Self {
        Self {
            jobs: Mutex::default(),
            throttle: Throttle::new(speed_limit),
            reported: Mutex::default(),
            arrivals: watch::Sender::new(()),
        }
    }

    pub(crate) fn someone_arrived(&self) {
        self.arrivals.send_replace(());
    }

    /// Ends every transfer, so that nothing keeps a closed console running.
    pub(crate) fn close(&self) {
        for job in lock(&self.jobs).drain(..) {
            lock(&job.sides).iter_mut().for_each(Side::end_round);
        }
    }

    /// Takes a PC out of every transfer.
    pub(crate) fn forget(&self, pc: &PublicKey) {
        lock(&self.jobs).retain(|job| {
            let mut sides = lock(&job.sides);
            sides.retain_mut(|side| {
                let stays = side.progress.pc != *pc;
                if !stays {
                    side.end_round();
                }
                stays
            });
            !sides.is_empty()
        });
    }
}

enum What {
    Out { wanted: HandOut, load: OnceCell<Result<Load, String>> },
    In(Collection),
}

struct Job {
    id: TransferId,
    what: What,
    started: Timestamp,
    turns: Semaphore,
    sides: Mutex<Vec<Side>>,
}

/// One PC's part in a transfer. Files are known by their position in the list.
struct Side {
    progress: Progress,
    /// Counts how often it was started and ended. A task from an earlier round has no
    /// say any more.
    round: u32,
    task: Option<AbortHandle>,
    /// Whose files they are now. Someone else who signs in gets all of them.
    user: Option<String>,
    /// The files that are done.
    settled: HashSet<usize>,
    /// The ones that didn't work. They get another chance if the teacher says so.
    failed: HashSet<usize>,
    /// The bytes of both.
    handled: u64,
    /// What the folders at the top are called there.
    names: HashMap<String, String>,
    /// Collected files that have changed since they were found.
    changed: HashMap<usize, FileStamp>,
    halfway: Option<Download>,
}

impl Side {
    fn new(pc: PublicKey, of_files: usize, of_bytes: u64) -> Self {
        let progress = Progress {
            pc,
            state: TransferState::Queued,
            files: 0,
            kept: 0,
            of_files,
            bytes: 0,
            of_bytes,
            problems: Vec::new(),
            can_retry: false,
        };
        Self {
            progress,
            round: 0,
            task: None,
            user: None,
            settled: HashSet::new(),
            failed: HashSet::new(),
            handled: 0,
            names: HashMap::new(),
            changed: HashMap::new(),
            halfway: None,
        }
    }

    fn end_round(&mut self) {
        self.round += 1;
        self.halfway = None;
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }

    fn end_in(&mut self, state: TransferState) {
        self.end_round();
        // Whatever else is a problem now will still be one next time.
        self.progress.can_retry = state != TransferState::Done || !self.failed.is_empty();
        self.progress.state = state;
    }

    /// The files that are left.
    fn open(&self, files: usize) -> Vec<usize> {
        let is_open = |at: &usize| !self.settled.contains(at) && !self.failed.contains(at);
        (0..files).filter(is_open).collect()
    }

    fn handle(&mut self, size: u64) {
        self.handled = self.handled.saturating_add(size);
        self.progress.bytes = self.handled;
    }
}

impl Job {
    /// What it's about, for everyone or for one PC.
    fn title(&self, pc: Option<&PublicKey>) -> String {
        match &self.what {
            What::Out { wanted, load } => {
                let load = load.get().and_then(|load| load.as_ref().ok());
                let name = load.map(|load| load.name.clone()).filter(|name| !name.is_empty());
                let first = || wanted.items.first().map(|item| name_of(item));
                let name = name.or_else(first).unwrap_or_default();
                summary(&name, wanted.items.len(), load.map_or(0, |load| load.files.len()))
            }
            What::In(wanted) => {
                let pickups = || {
                    let pickups = wanted.pickups.iter();
                    pickups.filter(|pickup| pc.is_none_or(|pc| pickup.pc == *pc))
                };
                let first = pickups().find_map(|pickup| pickup.files.first());
                let name = first.map(|file| safe_name(file.name())).unwrap_or_default();
                first_of(&name, pickups().map(|pickup| pickup.files.len()).sum())
            }
        }
    }

    fn place(&self) -> &Location {
        match &self.what {
            What::Out { wanted, .. } => &wanted.to,
            What::In(wanted) => &wanted.from,
        }
    }

    fn view(&self) -> Transfer {
        let (direction, folder) = match &self.what {
            What::Out { .. } => (Direction::ToStudents, None),
            What::In(wanted) => (Direction::FromStudents, Some(wanted.into.clone())),
        };
        Transfer {
            id: self.id,
            direction,
            title: self.title(None),
            place: self.place().clone(),
            folder,
            started: self.started,
            pcs: lock(&self.sides).iter().map(|side| side.progress.clone()).collect(),
        }
    }

    fn is_over(&self) -> bool {
        lock(&self.sides).iter().all(|side| side.progress.state.is_over())
    }

    /// Writes down how it ended with one PC.
    fn log(&self, shared: &Shared, progress: &Progress) {
        let action = match &self.what {
            What::Out { .. } => "files.send",
            What::In(_) => "files.collect",
        };
        let Progress { files, of_files, problems, state, .. } = progress;
        let outcome = match (state, problems.first()) {
            (TransferState::Done, None) => Outcome::Done,
            (TransferState::Done, Some(FileProblem { file, reason })) => {
                let others = first_of(file, problems.len());
                Outcome::Refused(format!("{files} of {of_files} files arrived. {others}: {reason}"))
            }
            (TransferState::Failed(reason), _) => Outcome::Refused(reason.clone()),
            _ => Outcome::Refused(format!("stopped after {files} of {of_files} files")),
        };
        let settings = shared.settings();
        let record = ActionRecord {
            actor: settings.display_name.clone(),
            target: settings.pc(&progress.pc).map(|pc| pc.name.clone()).unwrap_or_default(),
            action: action.into(),
            detail: format!("{} ({})", self.title(Some(&progress.pc)), self.place()),
            outcome,
        };
        drop(settings);
        shared.log.write(Timestamp::now(), record);
    }
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// Why it doesn't go on.
#[derive(Debug, PartialEq)]
enum Halt {
    /// This file doesn't work, but others may.
    File(String),
    /// The connection is gone, or nobody is signed in.
    Away,
    /// The PC knows nothing about these files. Perhaps someone else is signed in now.
    Forgotten,
    /// The teacher has stopped it.
    Stopped,
    /// Nothing will work with this PC.
    Failed(String),
}

fn nonsense() -> Halt {
    Halt::Failed("the PC gave an answer that makes no sense".into())
}

fn check(answer: Result<Reply, RequestError>) -> Result<Reply, Halt> {
    match answer {
        Ok(Reply::Files(FileReply::Unannounced)) => Err(Halt::Forgotten),
        Ok(reply) => Ok(reply),
        Err(RequestError::Refused(Refusal::Failed(reason))) => Err(Halt::File(reason)),
        Err(RequestError::Offline | RequestError::Refused(Refusal::NoUser)) => Err(Halt::Away),
        Err(error) => Err(Halt::Failed(error.to_string())),
    }
}

/// Takes care of one PC in a transfer.
struct Task {
    shared: Arc<Shared>,
    job: Arc<Job>,
    pc: PublicKey,
    round: u32,
}

/// A task while its PC is there.
struct Visit<'a> {
    task: &'a Task,
    session: Session,
}

impl Visit<'_> {
    fn ask(&self, command: FileCommand) -> Answer {
        self.session.ask(&Command::Files(command))
    }
}

impl Task {
    async fn run(self) {
        let state = match self.go().await {
            Ok(()) => TransferState::Done,
            Err(Halt::File(reason) | Halt::Failed(reason)) => TransferState::Failed(reason),
            Err(_) => return,
        };
        let ended = self.with(|side| {
            let progress = &side.progress;
            let is_empty = progress.files == 0 && progress.kept == 0;
            let state = match progress.problems.first() {
                Some(problem) if is_empty && state == TransferState::Done => {
                    TransferState::Failed(problem.reason.clone())
                }
                _ => state,
            };
            // This is the task itself, which is about to end anyway.
            side.task = None;
            side.end_in(state);
            side.progress.clone()
        });
        if let Ok(progress) = ended {
            self.job.log(&self.shared, &progress);
            self.shared.report(true);
        }
    }

    async fn go(&self) -> Result<(), Halt> {
        let load = match &self.job.what {
            What::Out { wanted, load } => {
                let load = load.get_or_init(|| Load::read(wanted.items.clone())).await;
                let load = load.as_ref().map_err(|reason| Halt::Failed(reason.clone()))?;
                self.with(|side| {
                    side.progress.problems.extend_from_slice(&load.problems);
                    (side.progress.of_files, side.progress.of_bytes) =
                        (load.files.len() + load.problems.len(), load.bytes);
                })?;
                if load.is_empty() {
                    return Ok(());
                }
                Some(load)
            }
            What::In(_) => None,
        };
        let mut attempts = 0;
        loop {
            let session = self.signed_in().await?;
            self.set_state(TransferState::Queued)?;
            let turn = self.job.turns.acquire().await.map_err(|_| Halt::Stopped)?;
            // Much may have happened while others came first.
            let Some(user) = session.user() else { continue };
            self.set_state(TransferState::Running)?;
            let handled = || self.with(|side| (side.settled.len(), side.progress.bytes));
            let before = handled()?;
            let visit = Visit { task: self, session };
            let result = match (&self.job.what, load) {
                (What::Out { wanted, .. }, Some(load)) => {
                    self.with(|side| side.meet(user, load))?;
                    visit.send(wanted, load).await
                }
                (What::In(wanted), _) => {
                    let mut pickups = wanted.pickups.iter();
                    match pickups.find(|pickup| pickup.pc == self.pc) {
                        Some(pickup) if pickup.user != user => {
                            Err(Halt::Failed(SOMEONE_ELSE.into()))
                        }
                        Some(pickup) => visit.collect(wanted, pickup).await,
                        None => Ok(()),
                    }
                }
                (What::Out { .. }, None) => Ok(()),
            };
            match result {
                Err(Halt::Away) => {}
                Err(Halt::Forgotten) => {
                    attempts = if handled()? == before { attempts + 1 } else { 0 };
                    if attempts >= MOST_ATTEMPTS {
                        return Err(Halt::Failed("the PC keeps losing track of the files".into()));
                    }
                }
                result => return result,
            }
            drop(turn);
            sleep(PAUSE).await;
        }
    }

    /// Waits until the PC is connected and someone is signed in there.
    async fn signed_in(&self) -> Result<Session, Halt> {
        let mut arrivals = self.shared.moves.arrivals.subscribe();
        loop {
            let session = self.shared.sessions().get(&self.pc).cloned();
            if let Some(session) = session.filter(|session| session.user().is_some()) {
                return Ok(session);
            }
            self.set_state(TransferState::Away)?;
            arrivals.changed().await.map_err(|_| Halt::Stopped)?;
        }
    }

    /// Looks at this PC's part, unless this round of it is over.
    fn with<T>(&self, act: impl FnOnce(&mut Side) -> T) -> Result<T, Halt> {
        let mut sides = lock(&self.job.sides);
        let is_ours = |side: &&mut Side| side.progress.pc == self.pc && side.round == self.round;
        sides.iter_mut().find(is_ours).map(act).ok_or(Halt::Stopped)
    }

    fn set_state(&self, state: TransferState) -> Result<(), Halt> {
        let before =
            self.with(|side| std::mem::replace(&mut side.progress.state, state.clone()))?;
        if before != state {
            self.shared.report(true);
        }
        Ok(())
    }

    /// One file is done.
    fn settle(&self, at: usize, size: u64, was_kept: bool) -> Result<(), Halt> {
        self.with(|side| {
            side.settled.insert(at);
            side.handle(size);
            let count = if was_kept { &mut side.progress.kept } else { &mut side.progress.files };
            *count += 1;
        })?;
        self.shared.report(false);
        Ok(())
    }

    /// One file didn't work.
    fn give_up(&self, at: usize, size: u64, file: String, reason: String) -> Result<(), Halt> {
        self.with(|side| {
            side.failed.insert(at);
            side.handle(size);
            side.progress.problems.push(FileProblem { file, reason });
        })?;
        self.shared.report(false);
        Ok(())
    }

    /// So much of the current file is there.
    fn got_to(&self, bytes: u64) -> Result<(), Halt> {
        self.with(|side| side.progress.bytes = side.handled.saturating_add(bytes))?;
        self.shared.report(false);
        Ok(())
    }
}

impl Side {
    /// Files are for a person. If it's someone else now, they get all of them.
    fn meet(&mut self, user: String, load: &Load) {
        let before = self.user.replace(user);
        if before.is_none() || before == self.user {
            return;
        }
        self.settled.clear();
        self.failed.clear();
        self.names.clear();
        self.handled = 0;
        let progress = &mut self.progress;
        (progress.files, progress.kept, progress.bytes) = (0, 0, 0);
        progress.problems.clone_from(&load.problems);
    }
}

impl Shared {
    /// Tells the interface that something has changed. Small steps don't count each.
    fn report(&self, matters: bool) {
        let mut reported = lock(&self.moves.reported);
        if matters || reported.is_none_or(|last| last.elapsed() >= PULSE) {
            *reported = Some(Instant::now());
            self.emit(ConsoleEvent::TransferChanged);
        }
    }
}

impl ConsoleHandle {
    /// Sends files and folders to PCs. Those that are away, or where nobody is signed
    /// in, get them as soon as that has changed.
    pub fn hand_out(&self, wanted: HandOut, pcs: &[PublicKey]) -> TransferId {
        let sides = pcs.iter().map(|pc| Side::new(*pc, 0, 0)).collect();
        self.start(What::Out { wanted, load: OnceCell::new() }, sides)
    }

    /// Copies files from PCs into a folder on this one.
    pub fn collect(&self, mut wanted: Collection) -> TransferId {
        // Two students may have the same name.
        let mut labels = HashSet::new();
        for pickup in &mut wanted.pickups {
            let (label, mut number) = (file_name(&pickup.label), 1);
            pickup.label.clone_from(&label);
            while !labels.insert(pickup.label.to_lowercase()) {
                number += 1;
                pickup.label = format!("{label} ({number})");
            }
        }
        let side = |pickup: &Pickup| {
            let sizes = pickup.files.iter().map(|file| file.stamp.size);
            // A student PC may claim anything.
            Side::new(pickup.pc, pickup.files.len(), sizes.fold(0, u64::saturating_add))
        };
        let sides = wanted.pickups.iter().map(side).collect();
        self.start(What::In(wanted), sides)
    }

    fn start(&self, what: What, sides: Vec<Side>) -> TransferId {
        let job = Arc::new(Job {
            id: new_id(),
            what,
            started: Timestamp::now(),
            turns: Semaphore::new(AT_ONCE),
            sides: Mutex::new(sides),
        });
        let mut jobs = lock(&self.shared.moves.jobs);
        if self.shared.is_closing() {
            return job.id;
        }
        if jobs.len() >= MOST_TRANSFERS
            && let Some(oldest) = jobs.iter().position(|job| job.is_over())
        {
            jobs.remove(oldest);
        }
        jobs.push(Arc::clone(&job));
        for side in &mut *lock(&job.sides) {
            self.set_off(&job, side);
        }
        drop(jobs);
        self.shared.report(true);
        job.id
    }

    fn set_off(&self, job: &Arc<Job>, side: &mut Side) {
        side.end_round();
        side.progress.state = TransferState::Queued;
        side.progress.can_retry = false;
        let task = Task {
            shared: Arc::clone(&self.shared),
            job: Arc::clone(job),
            pc: side.progress.pc,
            round: side.round,
        };
        side.task = Some(self.shared.runtime.spawn(task.run()).abort_handle());
    }

    fn job(&self, id: TransferId) -> Option<Arc<Job>> {
        lock(&self.shared.moves.jobs).iter().find(|job| job.id == id).cloned()
    }

    /// Everything that was sent or collected since the console started, latest first.
    pub fn transfers(&self) -> Vec<Transfer> {
        lock(&self.shared.moves.jobs).iter().rev().map(|job| job.view()).collect()
    }

    /// Stops a transfer for some PCs. What has arrived stays.
    pub fn stop_transfer(&self, id: TransferId, pcs: &[PublicKey]) {
        let Some(job) = self.job(id) else { return };
        let mut stopped = Vec::new();
        for side in &mut *lock(&job.sides) {
            if pcs.contains(&side.progress.pc) && !side.progress.state.is_over() {
                side.end_in(TransferState::Stopped);
                stopped.push(side.progress.clone());
            }
        }
        for progress in stopped {
            job.log(&self.shared, &progress);
            let session = self.shared.sessions().get(&progress.pc).cloned();
            if let Some(session) = session {
                let answer = session.ask(&Command::Files(FileCommand::Abandon(id)));
                self.shared.runtime.spawn(answer);
            }
        }
        self.shared.report(true);
    }

    /// Tries again with whatever didn't work or was stopped.
    pub fn retry_transfer(&self, id: TransferId, pcs: &[PublicKey]) {
        let Some(job) = self.job(id) else { return };
        for side in &mut *lock(&job.sides) {
            if pcs.contains(&side.progress.pc) && side.progress.can_retry {
                side.failed.clear();
                side.progress.problems.clear();
                side.handled = 0;
                let sizes = side.settled.iter().map(|at| job.size_of(*at, &side.progress.pc));
                side.handle(sizes.fold(0, u64::saturating_add));
                self.set_off(&job, side);
            }
        }
        self.shared.report(true);
    }

    /// Takes everything off the list that is over.
    pub fn clear_transfers(&self) {
        lock(&self.shared.moves.jobs).retain(|job| !job.is_over());
        self.shared.report(true);
    }

    /// Keeps all transfers together below so many bytes per second, from now on.
    pub fn set_speed_limit(&self, limit: Option<u64>) {
        self.shared.moves.throttle.set(limit);
    }

    /// Looks for files on a PC. `found` gets them as they turn up. Dropping this ends
    /// the search.
    pub async fn find_files(
        &self,
        pc: &PublicKey,
        at: Location,
        names: Vec<String>,
        deep: bool,
        mut found: impl FnMut(Vec<FoundFile>),
    ) -> Result<SearchEnd, RequestError> {
        let refused = |reason: &str| RequestError::Refused(Refusal::Failed(reason.to_owned()));
        let before = self.shared.user(pc);
        let id = new_id();
        let mut command = FileCommand::Find(Search { id, at, names, deep });
        let mut count = 0;
        loop {
            match self.request(pc, Command::Files(command)).await? {
                Reply::Files(FileReply::Found { files, left_out, more }) => {
                    count += files.len();
                    found(files);
                    if more && count < MOST_FILES {
                        command = FileCommand::FindMore(id);
                        continue;
                    }
                    let user = self.shared.user(pc);
                    if before.is_some() && user != before {
                        return Err(refused(SOMEONE_ELSE));
                    }
                    let user = user.unwrap_or_default();
                    return Ok(SearchEnd { user, left_out, is_cut: more });
                }
                Reply::Files(FileReply::Unannounced) => {
                    return Err(refused("the search was interrupted"));
                }
                _ => return Err(refused("the PC gave an answer that makes no sense")),
            }
        }
    }

    /// Puts files into the Recycle Bin of a PC, if `user` is still the one who is signed
    /// in. Says how many are gone, and what was wrong with the others.
    pub async fn delete_files(
        &self,
        pc: &PublicKey,
        user: &str,
        from: Location,
        files: &[String],
    ) -> Result<(usize, Vec<FileProblem>), RequestError> {
        let (mut gone, mut problems, mut files) = (0, Vec::new(), files);
        while !files.is_empty() {
            if self.shared.user(pc).is_some_and(|now| now != user) {
                let refusal = Refusal::Failed(SOMEONE_ELSE.to_owned());
                return Err(RequestError::Refused(refusal));
            }
            let (some, others) = files.split_at(fitting(files.iter().map(String::as_str)).max(1));
            let command = FileCommand::Delete { from: from.clone(), files: some.to_vec() };
            if let Reply::Files(FileReply::Deleted { gone: count, problems: others }) =
                self.request(pc, Command::Files(command)).await?
            {
                gone += count as usize;
                problems.extend(others);
            }
            files = others;
        }
        Ok((gone, problems))
    }
}

impl Shared {
    /// Who is signed in on a PC, as far as it has told.
    fn user(&self, pc: &PublicKey) -> Option<String> {
        self.sessions().get(pc).and_then(Session::user)
    }
}

impl Job {
    fn size_of(&self, at: usize, pc: &PublicKey) -> u64 {
        match &self.what {
            What::Out { load, .. } => {
                let load = load.get().and_then(|load| load.as_ref().ok());
                load.and_then(|load| load.files.get(at)).map_or(0, |item| item.file.stamp.size)
            }
            What::In(wanted) => {
                let pickup = wanted.pickups.iter().find(|pickup| pickup.pc == *pc);
                pickup.and_then(|pickup| pickup.files.get(at)).map_or(0, |file| file.stamp.size)
            }
        }
    }
}
