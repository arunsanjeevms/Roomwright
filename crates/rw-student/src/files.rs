//! Handles files on this PC, with the rights of whoever is signed in.
//!
//! One thread does it all, in the order in which the commands came. A slow drive then
//! never holds up anything else, and no two files can get in each other's way.

use std::{
    collections::{HashMap, VecDeque},
    fs::{self, File, OpenOptions, ReadDir},
    io::{self, ErrorKind, Read, Write},
    os::windows::fs::{FileExt, MetadataExt},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use rw_proto::{
    PublicKey, Refusal, Reply, Role, TransferId,
    files::{
        Afterwards, Delivery, FileCommand, FileProblem, FileReply, FileStamp, Folder, FoundFile,
        IfThere, LONGEST_PATH, Location, NewFile, PART_SIZE, Search, amount, is_program,
    },
};
use rw_store::{
    is_in_use, mark_from_internet, move_over, reserve_name, split_name, with_free_name,
};
use sha2::{Digest, Sha256};

use crate::{Deed, News, Platform, SessionId, Viewer, desk::Answering};

/// Files never take the last of a drive's room, which Windows itself needs.
pub const SPARE_ROOM: u64 = 200 * 1024 * 1024;
/// How long half a file waits for the rest.
const PATIENCE: Duration = Duration::from_secs(7 * 24 * 3600);
/// More unfinished deliveries than this don't come from a teacher.
const MOST_DELIVERIES: usize = 50;
/// A search answers at least this often, so that other files don't have to wait.
const SLICE: Duration = Duration::from_millis(700);
const FILES_IN_SLICE: usize = 500;
const TEXT_IN_SLICE: usize = 256 * 1024;
const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
const NO_ROOM: &str = "there is no room left here";

/// What handling files takes from this PC, or from a stand-in during tests. Every
/// error is a sentence for the teacher.
pub trait Disk: Send + Sync + 'static {
    /// Where this folder is for whoever is signed in. It may not exist yet.
    fn folder(&self, folder: &Folder) -> Result<PathBuf, String>;
    /// A folder of our own, where files stay until they are complete.
    fn incoming(&self) -> Result<PathBuf, String>;
    /// How many bytes still fit on the drive that an existing folder is on.
    fn room(&self, folder: &Path) -> Result<u64, String>;
    /// Lets everyone use a file who may use the folder that it was moved to.
    fn settle_in(&self, file: &Path);
    /// Puts files into the Recycle Bin. Where there is none, they stay.
    fn recycle(&self, files: &[PathBuf]) -> Vec<Result<(), String>>;
    /// Opens a file or folder, as a double click does.
    fn open(&self, what: &Path) -> Result<(), String>;
}

enum Job {
    Run { session: SessionId, viewer: Viewer, command: FileCommand, reply: Answering },
    Left(SessionId),
}

/// Passes commands on to the thread that handles files. Most sessions never need it,
/// so it starts with the first command.
pub(crate) struct Files {
    platform: Arc<dyn Platform>,
    jobs: Option<mpsc::Sender<Job>>,
}

impl Files {
    pub(crate) fn new(platform: Arc<dyn Platform>) -> Self {
        Self { platform, jobs: None }
    }

    pub(crate) fn run(
        &mut self,
        session: SessionId,
        viewer: Viewer,
        command: FileCommand,
        reply: Answering,
    ) {
        let jobs = self.jobs.get_or_insert_with(|| {
            let (jobs, inbox) = mpsc::channel();
            let worker = Worker::new(Arc::clone(&self.platform));
            let started = thread::Builder::new().name("files".into()).spawn(|| worker.work(inbox));
            if let Err(error) = started {
                tracing::error!(%error, "files can't be handled");
            }
            jobs
        });
        // If the thread is gone, dropping the way to answer says so.
        let _ = jobs.send(Job::Run { session, viewer, command, reply });
    }

    pub(crate) fn left(&self, session: SessionId) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(Job::Left(session));
        }
    }
}

/// A delivery that isn't complete. It outlives the connection.
struct Arriving {
    owner: PublicKey,
    /// The connection that it currently comes over.
    session: SessionId,
    from: String,
    delivery: Delivery,
    /// The folder that everything goes to.
    root: PathBuf,
    /// What has its place, and under which name. If the connection broke before the
    /// answer, the console sends the same again.
    placed: HashMap<String, String>,
    /// The file to open once everything is there.
    last: Option<PathBuf>,
    /// The first file that the student hasn't been told about, and how many there are.
    untold: Option<(String, usize)>,
    upload: Option<Upload>,
}

/// A larger file on its way.
struct Upload {
    file: NewFile,
    part: PathBuf,
    open: File,
    at: u64,
    hash: Sha256,
}

/// Files that a console may read.
struct Taken {
    root: PathBuf,
    files: Vec<String>,
    /// The one that was read last, by its number.
    open: Option<(u32, File)>,
}

struct Worker {
    platform: Arc<dyn Platform>,
    disk: Arc<dyn Disk>,
    /// Oldest first.
    deliveries: Vec<Arriving>,
    taken: HashMap<(SessionId, TransferId), Taken>,
    searches: HashMap<SessionId, Walk>,
    has_swept: bool,
}

impl Worker {
    fn new(platform: Arc<dyn Platform>) -> Self {
        let disk = platform.disk();
        Self {
            platform,
            disk,
            deliveries: Vec::new(),
            taken: HashMap::new(),
            searches: HashMap::new(),
            has_swept: false,
        }
    }

    fn work(mut self, inbox: mpsc::Receiver<Job>) {
        for job in inbox {
            match job {
                Job::Left(session) => self.left(session),
                Job::Run { viewer, command: FileCommand::Complete(id), reply, session } => {
                    self.complete(session, &viewer, id, reply);
                }
                Job::Run { session, viewer, command, reply } => {
                    let _ = reply.send(self.answer(session, &viewer, command));
                }
            }
        }
        for arriving in &mut self.deliveries {
            tell_arrived(&*self.platform, arriving, false);
        }
    }

    fn answer(
        &mut self,
        session: SessionId,
        viewer: &Viewer,
        command: FileCommand,
    ) -> Result<Reply, Refusal> {
        match self.carry_out(session, viewer, command) {
            Ok(reply) => Ok(reply),
            Err(Trouble::Unannounced) => Ok(Reply::Files(FileReply::Unannounced)),
            Err(Trouble::Reason(reason)) => Err(Refusal::Failed(reason)),
        }
    }

    fn carry_out(
        &mut self,
        session: SessionId,
        viewer: &Viewer,
        command: FileCommand,
    ) -> Result<Reply, Trouble> {
        let answer = match command {
            FileCommand::Deliver(delivery) => {
                self.deliver(session, viewer, delivery)?;
                return Ok(Reply::Done);
            }
            FileCommand::MakeFolder { id, path, fresh } => {
                make_folder(arriving(&mut self.deliveries, viewer, id)?, &path, fresh)?
            }
            FileCommand::Put { id, file, bytes } => self.put(viewer, id, &file, &bytes)?,
            FileCommand::Offer { id, file } => self.offer(viewer, id, file)?,
            FileCommand::Part { id, offset, bytes } => {
                receive(arriving(&mut self.deliveries, viewer, id)?, offset, &bytes)?
            }
            FileCommand::Finish { id, hash } => self.finish(viewer, id, hash)?,
            FileCommand::Abandon(id) => {
                self.abandon(session, viewer, id);
                return Ok(Reply::Done);
            }
            FileCommand::Find(search) => self.find(session, viewer, search)?,
            FileCommand::FindMore(id) => {
                let walk = self.searches.get_mut(&session).filter(|walk| walk.id == id);
                walk.ok_or(Trouble::Unannounced)?.go_on()
            }
            FileCommand::Take { id, from, files } => {
                self.take(session, viewer, id, &from, files)?;
                return Ok(Reply::Done);
            }
            FileCommand::Read { id, file, offset, stamp } => {
                let taken = self.taken.get_mut(&(session, id)).ok_or(Trouble::Unannounced)?;
                taken.read(file, offset, stamp)?
            }
            FileCommand::Delete { from, files } => self.delete(viewer, &from, files)?,
            FileCommand::Complete(_) => return Ok(Reply::Done),
        };
        Ok(Reply::Files(answer))
    }

    fn tell(&self, viewer: &Viewer, deed: Deed) {
        self.platform.tell(&News { from: viewer.name.clone(), deed });
    }

    /// Where a folder is on this PC, whether it exists or not.
    fn locate(&self, place: &Location) -> Result<PathBuf, String> {
        Ok(below(self.disk.folder(&place.folder)?, &place.below))
    }

    /// The folder for half a file. What nobody has asked for in a long time goes.
    fn incoming(&mut self) -> Result<PathBuf, String> {
        let folder = self.disk.incoming()?;
        let failed = |error: io::Error| explain(&error, "the folder for new files");
        fs::create_dir_all(&folder).map_err(failed)?;
        if !std::mem::replace(&mut self.has_swept, true) {
            for entry in fs::read_dir(&folder).map_err(failed)?.flatten() {
                let modified = entry.metadata().and_then(|facts| facts.modified());
                let is_old =
                    modified.is_ok_and(|time| time.elapsed().is_ok_and(|age| age > PATIENCE));
                if is_old {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        Ok(folder)
    }

    // ---- Files that arrive

    fn deliver(
        &mut self,
        session: SessionId,
        viewer: &Viewer,
        delivery: Delivery,
    ) -> Result<(), String> {
        let root = self.locate(&delivery.to)?;
        fs::create_dir_all(&root).map_err(|error| explain(&error, &delivery.to.to_string()))?;
        let incoming = self.incoming()?;
        // Half a file from before takes up its room already.
        let parts = fs::read_dir(&incoming).into_iter().flatten().flatten();
        let have: u64 = parts.filter_map(|part| part.metadata().ok()).map(|part| part.len()).sum();
        let wanted = delivery.bytes.saturating_sub(have);
        for folder in [&incoming, &root] {
            let room = self.disk.room(folder)?.saturating_sub(SPARE_ROOM);
            if room == 0 && wanted > 0 {
                return Err(NO_ROOM.into());
            }
            if room < wanted {
                let (needed, room) = (amount(delivery.bytes), amount(room));
                return Err(format!("this needs {needed}, and there is only room for {room} here"));
            }
        }
        let known = self
            .deliveries
            .iter_mut()
            .find(|known| known.owner == viewer.key && known.delivery.id == delivery.id);
        if let Some(known) = known {
            known.upload = None;
            (known.session, known.root, known.delivery) = (session, root, delivery);
            return Ok(());
        }
        if self.deliveries.len() >= MOST_DELIVERIES {
            tell_arrived(&*self.platform, &mut self.deliveries.remove(0), false);
        }
        self.deliveries.push(Arriving {
            owner: viewer.key,
            session,
            from: viewer.name.clone(),
            delivery,
            root,
            placed: HashMap::new(),
            last: None,
            untold: None,
            upload: None,
        });
        Ok(())
    }

    fn put(
        &mut self,
        viewer: &Viewer,
        id: TransferId,
        file: &NewFile,
        bytes: &[u8],
    ) -> Result<FileReply, Trouble> {
        let part = self.incoming()?.join(format!("{:016x}.put", id.0));
        let arriving = arriving(&mut self.deliveries, viewer, id)?;
        if let Some(answer) = arriving.is_settled(file) {
            return Ok(answer);
        }
        let written = File::create(&part).and_then(|mut open| open.write_all(bytes));
        let placed = written
            .map_err(|error| explain(&error, &file.name))
            .and_then(|()| arriving.place(&*self.disk, file, &part));
        if placed.is_err() {
            let _ = fs::remove_file(&part);
        }
        Ok(placed?)
    }

    fn offer(
        &mut self,
        viewer: &Viewer,
        id: TransferId,
        file: NewFile,
    ) -> Result<FileReply, Trouble> {
        let incoming = self.incoming()?;
        let busy: Vec<PathBuf> = self
            .deliveries
            .iter()
            .filter(|other| (other.owner, other.delivery.id) != (viewer.key, id))
            .filter_map(|other| Some(other.upload.as_ref()?.part.clone()))
            .collect();
        let arriving = arriving(&mut self.deliveries, viewer, id)?;
        arriving.upload = None;
        if let Some(answer) = arriving.is_settled(&file) {
            return Ok(answer);
        }
        // The same file for the same place goes on where it stopped, even days later.
        let name = part_name(arriving, &file);
        let part = (1..)
            .map(|number| incoming.join(format!("{name}-{number}.part")))
            .find(|part| !busy.contains(part))
            .unwrap_or_default();
        let begin = || -> io::Result<(File, u64, Sha256)> {
            let mut open = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&part)?;
            if open.metadata()?.len() > file.stamp.size {
                open.set_len(0)?;
            }
            let (mut have, mut hash) = (0, Sha256::new());
            let mut buffer = vec![0; 1024 * 1024];
            loop {
                let read = open.read(&mut buffer)?;
                if read == 0 {
                    return Ok((open, have, hash));
                }
                hash.update(&buffer[..read]);
                have += read as u64;
            }
        };
        let (open, have, hash) = begin().map_err(|error| explain(&error, &file.name))?;
        arriving.upload = Some(Upload { file, part, open, at: have, hash });
        Ok(FileReply::Ready { have })
    }

    fn finish(
        &mut self,
        viewer: &Viewer,
        id: TransferId,
        hash: [u8; 32],
    ) -> Result<FileReply, Trouble> {
        let arriving = arriving(&mut self.deliveries, viewer, id)?;
        let Upload { file, part, open, at, hash: ours } =
            arriving.upload.take().ok_or(Trouble::Unannounced)?;
        drop(open);
        if at != file.stamp.size || ours.finalize().as_slice() != hash {
            // Going on from here could never end well.
            let _ = fs::remove_file(&part);
            return Ok(FileReply::Damaged);
        }
        Ok(arriving.place(&*self.disk, &file, &part)?)
    }

    fn complete(&mut self, session: SessionId, viewer: &Viewer, id: TransferId, reply: Answering) {
        self.taken.remove(&(session, id));
        let position = self
            .deliveries
            .iter()
            .position(|known| known.owner == viewer.key && known.delivery.id == id);
        let Some(position) = position else {
            let _ = reply.send(Ok(Reply::Done));
            return;
        };
        let mut arriving = self.deliveries.remove(position);
        let (platform, disk) = (Arc::clone(&self.platform), Arc::clone(&self.disk));
        let is_admin = viewer.role.allows(Role::Admin);
        let finish = move || {
            let what = match arriving.delivery.then {
                Afterwards::Nothing => None,
                Afterwards::OpenFile => arriving.last.take(),
                Afterwards::ShowFolder => Some(arriving.root.clone()),
            };
            let result = match &what {
                None => Ok(()),
                // The name may not be the one that was announced.
                Some(file) if !is_admin && is_program(&name_of(file)) => {
                    Err(Refusal::NeedsRole(Role::Admin))
                }
                Some(what) => disk.open(what).map_err(Refusal::Failed),
            };
            let opened = result.is_ok() && arriving.delivery.then == Afterwards::OpenFile;
            tell_arrived(&*platform, &mut arriving, opened);
            let _ = reply.send(result.map(|()| Reply::Done));
        };
        // A large program can take a while to start.
        thread::spawn(finish);
    }

    fn abandon(&mut self, session: SessionId, viewer: &Viewer, id: TransferId) {
        self.taken.remove(&(session, id));
        self.searches.remove(&session);
        let is_it = |known: &mut Arriving| known.owner == viewer.key && known.delivery.id == id;
        for mut arriving in self.deliveries.extract_if(.., is_it) {
            if let Some(Upload { part, open, .. }) = arriving.upload.take() {
                drop(open);
                let _ = fs::remove_file(part);
            }
            tell_arrived(&*self.platform, &mut arriving, false);
        }
    }

    fn left(&mut self, session: SessionId) {
        self.searches.remove(&session);
        self.taken.retain(|(other, _), _| *other != session);
        for arriving in self.deliveries.iter_mut().filter(|known| known.session == session) {
            arriving.upload = None;
            tell_arrived(&*self.platform, arriving, false);
        }
    }

    // ---- Files that are here

    fn find(
        &mut self,
        session: SessionId,
        viewer: &Viewer,
        search: Search,
    ) -> Result<FileReply, String> {
        let root = self.locate(&search.at)?;
        let folder = search.at.to_string();
        let entries = fs::read_dir(&root).map_err(|error| explain(&error, &folder))?;
        self.tell(viewer, Deed::LookedFor { what: search.names.join("; "), folder });
        let mut walk = Walk::new(root, entries, search);
        let first = walk.go_on();
        self.searches.insert(session, walk);
        Ok(first)
    }

    fn take(
        &mut self,
        session: SessionId,
        viewer: &Viewer,
        id: TransferId,
        from: &Location,
        files: Vec<String>,
    ) -> Result<(), String> {
        let root = self.locate(from)?;
        let name = files.first().map(|path| name_of(Path::new(path))).unwrap_or_default();
        self.tell(viewer, Deed::Collected { name, count: files.len(), folder: from.to_string() });
        self.taken.insert((session, id), Taken { root, files, open: None });
        Ok(())
    }

    fn delete(
        &mut self,
        viewer: &Viewer,
        from: &Location,
        files: Vec<String>,
    ) -> Result<FileReply, String> {
        let root = self.locate(from)?;
        let (mut there, mut problems) = (Vec::new(), Vec::new());
        for file in files {
            let path = below(root.clone(), &file);
            let reason = match fs::symlink_metadata(&path) {
                Ok(facts) if facts.is_file() => {
                    there.push((file, path));
                    continue;
                }
                Ok(_) => format!("{file} isn't a file"),
                Err(error) => explain(&error, &file),
            };
            problems.push(FileProblem { file, reason });
        }
        let paths: Vec<PathBuf> = there.iter().map(|(_, path)| path.clone()).collect();
        let results = if paths.is_empty() { Vec::new() } else { self.disk.recycle(&paths) };
        let mut gone = Vec::new();
        for ((file, _), result) in there.into_iter().zip(results) {
            match result {
                Ok(()) => gone.push(file),
                Err(reason) => problems.push(FileProblem { file, reason }),
            }
        }
        if let Some(first) = gone.first() {
            let (name, folder) = (name_of(Path::new(first)), from.to_string());
            self.tell(viewer, Deed::Deleted { name, count: gone.len(), folder });
        }
        Ok(FileReply::Deleted { gone: gone.len() as u32, problems })
    }
}

/// Why a command had no effect.
#[derive(Debug, PartialEq)]
enum Trouble {
    /// Nothing is known here about these files.
    Unannounced,
    /// A sentence for the teacher.
    Reason(String),
}

impl From<String> for Trouble {
    fn from(reason: String) -> Self {
        Self::Reason(reason)
    }
}

fn arriving<'a>(
    deliveries: &'a mut [Arriving],
    viewer: &Viewer,
    id: TransferId,
) -> Result<&'a mut Arriving, Trouble> {
    let mut deliveries = deliveries.iter_mut();
    let known = deliveries.find(|known| known.owner == viewer.key && known.delivery.id == id);
    known.ok_or(Trouble::Unannounced)
}

/// Tells the student what has come since the last time.
fn tell_arrived(platform: &dyn Platform, arriving: &mut Arriving, opened: bool) {
    if let Some((name, count)) = arriving.untold.take() {
        let folder = arriving.delivery.to.to_string();
        let deed = Deed::Received { name, count, folder, opened };
        platform.tell(&News { from: arriving.from.clone(), deed });
    }
}

fn receive(arriving: &mut Arriving, offset: u64, bytes: &[u8]) -> Result<FileReply, Trouble> {
    let upload = arriving.upload.as_mut().ok_or(Trouble::Unannounced)?;
    let end = offset.saturating_add(bytes.len() as u64);
    // After a part that failed, the others that were on their way would leave a hole.
    if offset != upload.at || end > upload.file.stamp.size {
        arriving.upload = None;
        return Err(Trouble::Unannounced);
    }
    if let Err(error) = upload.open.write_all(bytes) {
        let reason = explain(&error, &upload.file.name);
        arriving.upload = None;
        return Err(reason.into());
    }
    upload.hash.update(bytes);
    upload.at = end;
    Ok(FileReply::Ready { have: end })
}

fn make_folder(arriving: &mut Arriving, path: &str, fresh: bool) -> Result<FileReply, String> {
    if let Some(name) = arriving.placed.get(path) {
        return Ok(FileReply::Placed(name.clone()));
    }
    let wanted = below(arriving.root.clone(), path);
    let made = if fresh && arriving.delivery.if_there == IfThere::KeepBoth {
        let parent = wanted.parent().unwrap_or(&arriving.root);
        fs::create_dir_all(parent)
            .and_then(|()| with_free_name(&wanted, |path| fs::create_dir(path)))
    } else {
        fs::create_dir_all(&wanted).map(|()| wanted.clone())
    };
    let made = made.map_err(|error| match error.kind() {
        ErrorKind::AlreadyExists => format!("{path} is a file here and not a folder"),
        _ => explain(&error, path),
    })?;
    let name = name_of(&made);
    arriving.placed.insert(path.to_owned(), name.clone());
    Ok(FileReply::Placed(name))
}

impl Arriving {
    /// The answer if there's nothing to do for a file.
    fn is_settled(&mut self, file: &NewFile) -> Option<FileReply> {
        let path = file.path();
        if let Some(name) = self.placed.get(&path) {
            return Some(FileReply::Placed(name.clone()));
        }
        let target = below(self.root.clone(), &path);
        let stays = self.delivery.if_there == IfThere::Leave && target.exists();
        stays.then(|| {
            self.last = Some(target);
            FileReply::Kept
        })
    }

    /// Gives a complete file its place.
    fn place(&mut self, disk: &dyn Disk, file: &NewFile, part: &Path) -> Result<FileReply, String> {
        let failed = |error: io::Error| explain(&error, &file.name);
        if let Some(answer) = self.is_settled(file) {
            let _ = fs::remove_file(part);
            return Ok(answer);
        }
        let target = below(self.root.clone(), &file.path());
        if let Some(folder) = target.parent() {
            fs::create_dir_all(folder).map_err(failed)?;
        }
        if file.from_internet {
            mark_from_internet(part);
        }
        // Last, because the note above counts as a change.
        let open = OpenOptions::new().write(true).open(part).map_err(failed)?;
        open.set_modified(file.stamp.time()).map_err(failed)?;
        drop(open);

        if self.delivery.if_there == IfThere::Replace && target.exists() {
            if target.is_dir() {
                return Err(format!("{} is a folder here", file.name));
            }
            put_away(disk, &target).map_err(failed)?;
        }
        // An empty file keeps the name until the right one takes its place.
        let target = reserve_name(&target).map_err(failed)?;
        if let Err(error) = move_over(part, &target) {
            let _ = fs::remove_file(&target);
            return Err(failed(error));
        }
        disk.settle_in(&target);

        let name = name_of(&target);
        self.placed.insert(file.path(), name.clone());
        self.untold.get_or_insert_with(|| (name.clone(), 0)).1 += 1;
        self.last = Some(target);
        Ok(FileReply::Placed(name))
    }
}

/// Gets an old file out of the way of a new one without losing it.
fn put_away(disk: &dyn Disk, old: &Path) -> io::Result<()> {
    let recycled = disk.recycle(&[old.to_owned()]);
    if recycled.iter().all(Result::is_ok) && !old.exists() {
        return Ok(());
    }
    // Network drives have no Recycle Bin, for example.
    let (stem, ending) = split_name(old);
    for number in 1..1000 {
        let label = if number == 1 { "old".to_owned() } else { format!("old {number}") };
        let other = old.with_file_name(format!("{stem} ({label}){ending}"));
        if !other.exists() {
            return fs::rename(old, other);
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// The name for half a file. It is the same whenever the same file is sent to the same
/// place, and tells nothing about it.
fn part_name(arriving: &Arriving, file: &NewFile) -> String {
    let mut hash = Sha256::new();
    hash.update(arriving.owner.0);
    hash.update(file.stamp.size.to_le_bytes());
    hash.update(file.stamp.modified.to_le_bytes());
    hash.update(below(arriving.root.clone(), &file.path()).as_os_str().as_encoded_bytes());
    hash.finalize().iter().take(16).map(|byte| format!("{byte:02x}")).collect()
}

fn below(folder: PathBuf, path: &str) -> PathBuf {
    if path.is_empty() { folder } else { folder.join(path) }
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// Says what went wrong with a file or folder, for the teacher.
fn explain(error: &io::Error, what: &str) -> String {
    match error.kind() {
        _ if is_in_use(error) => format!("{what} is open in a program here"),
        ErrorKind::NotFound => format!("{what} can't be found here"),
        ErrorKind::PermissionDenied => format!("this user isn't allowed to use {what}"),
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => NO_ROOM.into(),
        _ => format!("{what}: {error}"),
    }
}

impl Taken {
    fn read(&mut self, file: u32, offset: u64, stamp: FileStamp) -> Result<FileReply, String> {
        let path = self.files.get(file as usize).ok_or("this file wasn't announced")?;
        let failed = |error: io::Error| explain(&error, path);
        let open = match self.open.take() {
            Some((number, open)) if number == file => open,
            _ => File::open(below(self.root.clone(), path)).map_err(failed)?,
        };
        let now = FileStamp::from(&open.metadata().map_err(failed)?);
        if now != stamp {
            return Ok(FileReply::Changed(now));
        }
        let wanted = stamp.size.saturating_sub(offset).min(PART_SIZE as u64) as usize;
        let mut bytes = vec![0; wanted];
        let mut have = 0;
        while have < wanted {
            match open.seek_read(&mut bytes[have..], offset + have as u64).map_err(failed)? {
                0 => break,
                read => have += read,
            }
        }
        bytes.truncate(have);
        self.open = Some((file, open));
        Ok(FileReply::Bytes(bytes.into()))
    }
}

/// A search that is under way. The folders at the top come first.
struct Walk {
    id: TransferId,
    root: PathBuf,
    names: Vec<Vec<char>>,
    deep: bool,
    /// The folder that is being looked at, by its path from the root.
    now: Option<(String, ReadDir)>,
    folders: VecDeque<String>,
    left_out: u32,
}

impl Walk {
    fn new(root: PathBuf, entries: ReadDir, search: Search) -> Self {
        let names = search.names.iter().map(|name| lowered(name.trim())).collect();
        Self {
            id: search.id,
            root,
            names,
            deep: search.deep,
            now: Some((String::new(), entries)),
            folders: VecDeque::new(),
            left_out: 0,
        }
    }

    fn go_on(&mut self) -> FileReply {
        let end = Instant::now() + SLICE;
        let (mut files, mut text) = (Vec::new(), 0);
        while let Some((folder, entries)) = &mut self.now {
            if files.len() >= FILES_IN_SLICE || text >= TEXT_IN_SLICE || Instant::now() >= end {
                return FileReply::Found { files, left_out: self.left_out, more: true };
            }
            let Some(entry) = entries.next() else {
                self.next_folder();
                continue;
            };
            // On Windows this takes no further look at the drive.
            let facts = entry.and_then(|entry| Ok((entry.file_name(), entry.metadata()?)));
            let Ok((name, facts)) = facts else {
                self.left_out += 1;
                continue;
            };
            // Links lead elsewhere, or in circles. OneDrive's files don't count as links.
            if facts.file_attributes() & HIDDEN_OR_SYSTEM != 0 || facts.file_type().is_symlink() {
                continue;
            }
            let path = name.to_str().map(|name| match &**folder {
                "" => name.to_owned(),
                folder => format!("{folder}\\{name}"),
            });
            let path = path.filter(|path| path.len() <= LONGEST_PATH);
            if facts.is_dir() {
                match path {
                    Some(path) if self.deep => self.folders.push_back(path),
                    None => self.left_out += 1,
                    Some(_) => {}
                }
            } else if self.names.is_empty() || {
                let name = lowered(&name.to_string_lossy());
                self.names.iter().any(|pattern| fits(&name, pattern))
            } {
                match path {
                    Some(path) => {
                        text += path.len();
                        files.push(FoundFile { path, stamp: FileStamp::from(&facts) });
                    }
                    None => self.left_out += 1,
                }
            }
        }
        FileReply::Found { files, left_out: self.left_out, more: false }
    }

    fn next_folder(&mut self) {
        self.now = None;
        while let Some(folder) = self.folders.pop_front() {
            match fs::read_dir(self.root.join(&folder)) {
                Ok(entries) => {
                    self.now = Some((folder, entries));
                    return;
                }
                Err(_) => self.left_out += 1,
            }
        }
    }
}

fn lowered(text: &str) -> Vec<char> {
    text.to_lowercase().chars().collect()
}

/// `*` stands for any letters, and `?` for a single one. A pattern without them fits
/// every name that it is a part of. Both have to be in small letters.
fn fits(name: &[char], pattern: &[char]) -> bool {
    if !pattern.contains(&'*') && !pattern.contains(&'?') {
        return pattern.is_empty() || name.windows(pattern.len()).any(|part| part == pattern);
    }
    // Windows has always taken this as every file, even one without a dot.
    if pattern == ['*', '.', '*'] {
        return true;
    }
    let (mut at, mut next) = (0, 0);
    // The last `*`, and how far into the name it reaches so far.
    let mut star: Option<(usize, usize)> = None;
    while at < name.len() {
        match pattern.get(next) {
            Some('*') => {
                star = Some((next, at));
                next += 1;
            }
            Some(letter) if *letter == '?' || *letter == name[at] => {
                (at, next) = (at + 1, next + 1);
            }
            _ => {
                let Some((position, reach)) = star else { return false };
                star = Some((position, reach + 1));
                (at, next) = (reach + 1, position + 1);
            }
        }
    }
    pattern[next..].iter().all(|letter| *letter == '*')
}

#[cfg(test)]
mod tests {
    use std::{os::windows::fs::OpenOptionsExt, slice::from_ref};

    use bytes::Bytes;
    use tokio::sync::oneshot;

    use super::*;
    use crate::SimulatedPc;

    const ID: TransferId = TransferId(1);
    const NOW: SessionId = SessionId(1);

    fn teacher(role: Role) -> Viewer {
        let (key, name) = (PublicKey([1; 32]), "Ms Rivera".into());
        Viewer { key, name, role, may_ask_for_camera: false }
    }

    fn at(folder: Folder, below: &str) -> Location {
        Location { folder, below: below.into() }
    }

    fn documents() -> Location {
        at(Folder::Documents, "")
    }

    fn file(folder: &str, name: &str, contents: &[u8]) -> NewFile {
        let stamp = FileStamp { size: contents.len() as u64, modified: 17_000_000_000_000_000 };
        NewFile { folder: folder.into(), name: name.into(), stamp, from_internet: false }
    }

    struct Bench {
        pc: Arc<SimulatedPc>,
        worker: Worker,
        role: Role,
    }

    impl Bench {
        fn new() -> Self {
            let pc = Arc::new(SimulatedPc::new(1));
            Self { worker: Worker::new(pc.clone()), pc, role: Role::Teacher }
        }

        fn run(&mut self, command: FileCommand) -> Result<FileReply, String> {
            assert!(command.is_valid(), "{command:?}");
            match self.worker.answer(NOW, &teacher(self.role), command) {
                Ok(Reply::Files(answer)) => Ok(answer),
                Ok(Reply::Done) => Ok(FileReply::Kept),
                Err(Refusal::Failed(reason)) => Err(reason),
                other => panic!("{other:?} has nothing to do with files"),
            }
        }

        fn announce(&mut self, if_there: IfThere, then: Afterwards) {
            self.announce_to(documents(), if_there, then).unwrap();
        }

        fn announce_to(
            &mut self,
            to: Location,
            if_there: IfThere,
            then: Afterwards,
        ) -> Result<(), String> {
            let name = "Plan.txt".into();
            let (items, files, bytes) = (1, 1, 1000);
            let delivery = Delivery { id: ID, to, if_there, then, name, items, files, bytes };
            self.run(FileCommand::Deliver(delivery)).map(drop)
        }

        fn put(&mut self, folder: &str, name: &str, contents: &'static [u8]) -> FileReply {
            let file = file(folder, name, contents);
            self.run(FileCommand::Put { id: ID, file, bytes: Bytes::from_static(contents) })
                .unwrap()
        }

        /// Completes the delivery, and waits until that has had its consequences.
        fn complete(&mut self) -> Result<Reply, Refusal> {
            let (reply, answer) = oneshot::channel();
            self.worker.complete(NOW, &teacher(self.role), ID, reply);
            answer.blocking_recv().unwrap()
        }

        fn text(&self, name: &str) -> String {
            fs::read_to_string(self.pc.files().path(&documents()).join(name)).unwrap()
        }

        fn incoming(&self) -> usize {
            fs::read_dir(self.worker.disk.incoming().unwrap()).unwrap().count()
        }

        fn deeds(&self) -> Vec<Deed> {
            self.pc.news().into_iter().map(|news| news.deed).collect()
        }
    }

    fn placed(name: &str) -> FileReply {
        FileReply::Placed(name.into())
    }

    fn received(name: &str, count: usize, opened: bool) -> Deed {
        Deed::Received { name: name.into(), count, folder: "Documents".into(), opened }
    }

    #[test]
    fn a_small_file_gets_its_place_and_its_time() {
        let mut bench = Bench::new();
        bench.announce(IfThere::KeepBoth, Afterwards::Nothing);
        assert_eq!(bench.put("", "Plan.txt", b"rain"), placed("Plan.txt"));
        assert_eq!(bench.text("Plan.txt"), "rain");
        let path = bench.pc.files().path(&documents()).join("Plan.txt");
        let stamp = FileStamp::from(&fs::metadata(&path).unwrap());
        assert_eq!(stamp, file("", "", b"rain").stamp);
        assert!(!Path::new(&format!("{}:Zone.Identifier", path.display())).exists());
        assert_eq!(bench.incoming(), 0);

        // The answer may have been lost with the connection.
        assert_eq!(bench.put("", "Plan.txt", b"rain"), placed("Plan.txt"));
        assert_eq!(bench.pc.files().list(&documents()), ["Plan.txt"]);
        assert_eq!(bench.deeds(), []);
        bench.complete().unwrap();
        assert_eq!(bench.deeds(), [received("Plan.txt", 1, false)]);
        // That was the end of it.
        let again = FileCommand::Put { id: ID, file: file("", "b", b""), bytes: Bytes::new() };
        assert_eq!(bench.run(again), Ok(FileReply::Unannounced));
    }

    #[test]
    fn windows_still_knows_that_a_file_came_from_the_internet() {
        let mut bench = Bench::new();
        bench.announce(IfThere::KeepBoth, Afterwards::Nothing);
        let file = NewFile { from_internet: true, ..file("", "Plan.txt", b"rain") };
        let bytes = Bytes::from_static(b"rain");
        bench.run(FileCommand::Put { id: ID, file: file.clone(), bytes }).unwrap();
        let path = bench.pc.files().path(&documents()).join("Plan.txt");
        assert!(fs::exists(format!("{}:Zone.Identifier", path.display())).unwrap());
        assert_eq!(FileStamp::from(&fs::metadata(&path).unwrap()), file.stamp);
    }

    #[test]
    fn nothing_that_is_there_gets_lost() {
        let mut bench = Bench::new();
        let plan = || documents();
        bench.pc.files().put(&plan(), "Plan.txt", "mine").unwrap();
        bench.announce(IfThere::KeepBoth, Afterwards::Nothing);
        assert_eq!(bench.put("", "Plan.txt", b"new"), placed("Plan (2).txt"));
        assert_eq!((&*bench.text("Plan.txt"), &*bench.text("Plan (2).txt")), ("mine", "new"));
        bench.complete().unwrap();

        bench.announce(IfThere::Leave, Afterwards::Nothing);
        assert_eq!(bench.put("", "Plan.txt", b"new"), FileReply::Kept);
        assert_eq!(bench.put("", "Other.txt", b"new"), placed("Other.txt"));
        assert_eq!(bench.text("Plan.txt"), "mine");
        bench.complete().unwrap();

        bench.announce(IfThere::Replace, Afterwards::Nothing);
        assert_eq!(bench.put("", "Plan.txt", b"new"), placed("Plan.txt"));
        assert_eq!(bench.text("Plan.txt"), "new");
        assert_eq!(bench.pc.files().recycled(), ["Plan.txt"]);
        bench.complete().unwrap();

        bench.pc.files().take_bin_away();
        bench.announce(IfThere::Replace, Afterwards::Nothing);
        assert_eq!(bench.put("", "Plan.txt", b"newer"), placed("Plan.txt"));
        assert_eq!((&*bench.text("Plan.txt"), &*bench.text("Plan (old).txt")), ("newer", "new"));
        assert_eq!(bench.incoming(), 0);
    }

    #[test]
    fn a_file_that_is_open_can_not_be_replaced() {
        let mut bench = Bench::new();
        let mine = bench.pc.files().put(&documents(), "Plan.txt", "mine").unwrap();
        // This is how Word keeps others away.
        let open = OpenOptions::new().read(true).share_mode(1).open(&mine).unwrap();
        bench.announce(IfThere::Replace, Afterwards::Nothing);
        let file = file("", "Plan.txt", b"new");
        let put = FileCommand::Put { id: ID, file, bytes: Bytes::from_static(b"new") };
        assert_eq!(bench.run(put.clone()).unwrap_err(), "Plan.txt is open in a program here");
        assert_eq!((bench.text("Plan.txt"), bench.incoming()), ("mine".into(), 0));
        drop(open);
        assert_eq!(bench.run(put), Ok(placed("Plan.txt")));
    }

    #[test]
    fn folders_are_made_as_they_were() {
        let mut bench = Bench::new();
        let make = |path: &str, fresh| FileCommand::MakeFolder { id: ID, path: path.into(), fresh };
        bench.announce(IfThere::KeepBoth, Afterwards::ShowFolder);
        assert_eq!(bench.run(make("Project", true)), Ok(placed("Project")));
        assert_eq!(bench.put(r"Project\data", "a.csv", b"1;2"), placed("a.csv"));
        assert_eq!(bench.run(make(r"Project\empty", false)), Ok(placed("empty")));
        // After a dropout it is still the same folder.
        assert_eq!(bench.run(make("Project", true)), Ok(placed("Project")));
        bench.complete().unwrap();
        assert_eq!(bench.pc.files().opened(), [bench.pc.files().path(&documents())]);
        assert_eq!(bench.text(r"Project\data\a.csv"), "1;2");

        bench.announce(IfThere::KeepBoth, Afterwards::Nothing);
        assert_eq!(bench.run(make("Project", true)), Ok(placed("Project (2)")));
        bench.complete().unwrap();
        bench.announce(IfThere::Leave, Afterwards::Nothing);
        assert_eq!(bench.run(make("Project", true)), Ok(placed("Project")));
        bench.pc.files().put(&documents(), "Notes", "a file").unwrap();
        let refused = bench.run(make("Notes", false)).unwrap_err();
        assert_eq!(refused, "Notes is a file here and not a folder");
        let project = at(Folder::Documents, "Project");
        assert_eq!(bench.pc.files().list(&project), ["data", "empty"]);
    }

    #[test]
    fn a_larger_file_goes_on_where_it_stopped() {
        let mut bench = Bench::new();
        let contents: Vec<u8> = (0..700_000u32).map(|number| (number / 7) as u8).collect();
        let file = file("", "Film.mp4", &contents);
        let hash = <[u8; 32]>::from(Sha256::digest(&contents));
        let offer = || FileCommand::Offer { id: ID, file: file.clone() };
        let part = |from: usize, to: usize| {
            let bytes = Bytes::copy_from_slice(&contents[from..to]);
            FileCommand::Part { id: ID, offset: from as u64, bytes }
        };
        bench.announce(IfThere::KeepBoth, Afterwards::Nothing);
        assert_eq!(bench.run(part(0, 10)), Ok(FileReply::Unannounced));
        assert_eq!(bench.run(offer()), Ok(FileReply::Ready { have: 0 }));
        assert_eq!(bench.run(part(0, PART_SIZE)), Ok(FileReply::Ready { have: 262_144 }));
        // A part got lost, so the console has to offer the file again.
        assert_eq!(bench.run(part(400_000, 500_000)), Ok(FileReply::Unannounced));
        assert_eq!(bench.run(offer()), Ok(FileReply::Ready { have: 262_144 }));
        bench.worker.left(NOW);
        assert_eq!(bench.deeds(), []);

        // Even another delivery goes on with it.
        bench.worker.deliveries.clear();
        bench.announce(IfThere::KeepBoth, Afterwards::Nothing);
        assert_eq!(bench.run(offer()), Ok(FileReply::Ready { have: 262_144 }));
        assert_eq!(bench.run(part(262_144, 500_000)), Ok(FileReply::Ready { have: 500_000 }));
        assert_eq!(bench.run(part(500_000, 700_000)), Ok(FileReply::Ready { have: 700_000 }));
        assert_eq!(bench.pc.files().list(&documents()), Vec::<String>::new());
        assert_eq!(bench.run(FileCommand::Finish { id: ID, hash }), Ok(placed("Film.mp4")));
        let path = bench.pc.files().path(&documents()).join("Film.mp4");
        assert_eq!(fs::read(path).unwrap(), contents);
        assert_eq!(bench.run(offer()), Ok(placed("Film.mp4")));
        assert_eq!(bench.incoming(), 0);
    }

    #[test]
    fn a_damaged_file_starts_from_the_beginning() {
        let mut bench = Bench::new();
        let offer = FileCommand::Offer { id: ID, file: file("", "Film.mp4", &[7; 1000]) };
        bench.announce(IfThere::KeepBoth, Afterwards::Nothing);
        bench.run(offer.clone()).unwrap();
        let bytes = Bytes::from(vec![8; 1000]);
        bench.run(FileCommand::Part { id: ID, offset: 0, bytes }).unwrap();
        let hash = <[u8; 32]>::from(Sha256::digest([7; 1000]));
        assert_eq!(bench.run(FileCommand::Finish { id: ID, hash }), Ok(FileReply::Damaged));
        assert_eq!(bench.run(offer), Ok(FileReply::Ready { have: 0 }));
        // Half a file goes as soon as the teacher gives up on it.
        assert_eq!(bench.incoming(), 1);
        bench.run(FileCommand::Abandon(ID)).unwrap();
        assert_eq!((bench.incoming(), bench.deeds()), (0, vec![]));
    }

    #[test]
    fn a_drive_without_room_is_noticed_beforehand() {
        let mut bench = Bench::new();
        bench.pc.files().set_room(SPARE_ROOM + 999);
        let to = || at(Folder::Desktop, "Lesson");
        let refused = bench.announce_to(to(), IfThere::KeepBoth, Afterwards::Nothing).unwrap_err();
        assert_eq!(refused, "this needs 1.0 KB, and there is only room for 999 bytes here");
        bench.pc.files().set_room(SPARE_ROOM / 2);
        let refused = bench.announce_to(to(), IfThere::KeepBoth, Afterwards::Nothing).unwrap_err();
        assert_eq!(refused, NO_ROOM);
        bench.pc.files().set_room(SPARE_ROOM + 1000);
        bench.announce_to(to(), IfThere::KeepBoth, Afterwards::Nothing).unwrap();
        bench.pc.break_down(Some("the drive isn't ready"));
        let refused = bench.announce_to(to(), IfThere::KeepBoth, Afterwards::Nothing).unwrap_err();
        assert_eq!(refused, "the drive isn't ready");
    }

    #[test]
    fn programs_start_only_for_administrators() {
        let mut bench = Bench::new();
        bench.announce(IfThere::KeepBoth, Afterwards::OpenFile);
        bench.put("", "Plan.txt", b"rain");
        bench.complete().unwrap();
        let plan = bench.pc.files().path(&documents()).join("Plan.txt");
        assert_eq!(bench.pc.files().opened(), [plan]);
        assert_eq!(bench.deeds(), [received("Plan.txt", 1, true)]);

        // It was announced under another name.
        bench.announce(IfThere::KeepBoth, Afterwards::OpenFile);
        bench.put("", "setup.exe", b"MZ");
        assert_eq!(bench.complete(), Err(Refusal::NeedsRole(Role::Admin)));
        assert_eq!(bench.pc.files().opened().len(), 1);
        // It is there all the same, and the student knows.
        assert_eq!(bench.deeds()[1], received("setup.exe", 1, false));

        bench.role = Role::Admin;
        bench.announce(IfThere::Leave, Afterwards::OpenFile);
        assert_eq!(bench.put("", "setup.exe", b"MZ"), FileReply::Kept);
        bench.complete().unwrap();
        assert_eq!(bench.pc.files().opened().len(), 2);
    }

    #[test]
    fn the_student_hears_once_about_many_files() {
        let mut bench = Bench::new();
        bench.announce(IfThere::KeepBoth, Afterwards::Nothing);
        bench.put("", "a.txt", b"a");
        bench.put("", "b.txt", b"b");
        bench.worker.left(SessionId(9));
        assert_eq!(bench.deeds(), []);
        bench.worker.left(NOW);
        assert_eq!(bench.deeds(), [received("a.txt", 2, false)]);
        // The console is back and goes on.
        bench.announce(IfThere::KeepBoth, Afterwards::Nothing);
        assert_eq!(bench.put("", "b.txt", b"b"), placed("b.txt"));
        bench.put("", "c.txt", b"c");
        bench.complete().unwrap();
        assert_eq!(bench.deeds()[1..], [received("c.txt", 1, false)]);
    }

    fn search(names: &[&str], deep: bool) -> FileCommand {
        let names = names.iter().map(|&name| name.to_owned()).collect();
        FileCommand::Find(Search { id: ID, at: documents(), names, deep })
    }

    #[test]
    fn files_are_found_by_name_but_not_what_is_hidden() {
        let mut bench = Bench::new();
        let homework = at(Folder::Documents, r"Homework\Week 3");
        let files = bench.pc.files();
        files.put(&documents(), "Rain.docx", "1").unwrap();
        files.put(&homework, "The rain cycle.docx", "22").unwrap();
        files.put(&homework, "Map.png", "333").unwrap();
        let hidden = files.path(&documents()).join("~$Rain.docx");
        OpenOptions::new().write(true).create_new(true).attributes(2).open(hidden).unwrap();

        let mut found = |names: &[&str], deep| {
            let FileReply::Found { files, left_out: 0, more: false } =
                bench.run(search(names, deep)).unwrap()
            else {
                panic!("the search should be over");
            };
            let mut files: Vec<_> =
                files.into_iter().map(|file| (file.path, file.stamp.size)).collect();
            files.sort();
            files
        };
        let (rain, cycle) =
            (("Rain.docx".to_owned(), 1), (r"Homework\Week 3\The rain cycle.docx".to_owned(), 2));
        let map = (r"Homework\Week 3\Map.png".to_owned(), 3);
        assert_eq!(found(&["RAIN"], true), [cycle.clone(), rain.clone()]);
        assert_eq!(found(&["rain*"], true), from_ref(&rain));
        assert_eq!(found(&["*.docx"], false), from_ref(&rain));
        assert_eq!(found(&["*.png", "cycle"], true), [map.clone(), cycle.clone()]);
        assert_eq!(found(&[], true), [map, cycle, rain]);
        let looked = Deed::LookedFor { what: "*.png; cycle".into(), folder: "Documents".into() };
        assert_eq!(bench.deeds()[3], looked);

        let nowhere = Search { id: ID, at: documents(), names: vec![], deep: false };
        let nowhere = Search { at: at(Folder::Documents, "Nowhere"), ..nowhere };
        fs::remove_dir(bench.pc.files().path(&nowhere.at)).unwrap();
        let refused = bench.run(FileCommand::Find(nowhere)).unwrap_err();
        assert_eq!(refused, r"Documents\Nowhere can't be found here");
    }

    #[test]
    fn a_long_search_answers_in_between() {
        let mut bench = Bench::new();
        for number in 0..FILES_IN_SLICE + 20 {
            bench.pc.files().put(&documents(), &format!("{number}.txt"), "").unwrap();
        }
        let FileReply::Found { files, more: true, .. } = bench.run(search(&[], true)).unwrap()
        else {
            panic!("there should be more");
        };
        assert_eq!(files.len(), FILES_IN_SLICE);
        let other = bench.run(FileCommand::FindMore(TransferId(2)));
        assert_eq!(other, Ok(FileReply::Unannounced));
        let FileReply::Found { files, more: false, .. } =
            bench.run(FileCommand::FindMore(ID)).unwrap()
        else {
            panic!("that should be all");
        };
        assert_eq!(files.len(), 20);
        bench.worker.left(NOW);
        assert_eq!(bench.run(FileCommand::FindMore(ID)), Ok(FileReply::Unannounced));
    }

    #[test]
    fn only_announced_files_can_be_read_and_only_unchanged() {
        let mut bench = Bench::new();
        let contents = vec![5; PART_SIZE + 10];
        let path = bench.pc.files().put(&documents(), "Rain.docx", &contents).unwrap();
        let stamp = FileStamp::from(&fs::metadata(&path).unwrap());
        let read = |file, offset, stamp| FileCommand::Read { id: ID, file, offset, stamp };
        assert_eq!(bench.run(read(0, 0, stamp)), Ok(FileReply::Unannounced));
        let files = vec!["Rain.docx".to_owned(), "Gone.docx".to_owned()];
        bench.run(FileCommand::Take { id: ID, from: documents(), files }).unwrap();
        let collected =
            Deed::Collected { name: "Rain.docx".into(), count: 2, folder: "Documents".into() };
        assert_eq!(bench.deeds(), [collected]);

        let first = FileReply::Bytes(contents[..PART_SIZE].to_vec().into());
        assert_eq!(bench.run(read(0, 0, stamp)), Ok(first));
        let rest = FileReply::Bytes(vec![5; 10].into());
        assert_eq!(bench.run(read(0, PART_SIZE as u64, stamp)), Ok(rest));
        assert_eq!(bench.run(read(1, 0, stamp)).unwrap_err(), "Gone.docx can't be found here");
        assert_eq!(bench.run(read(2, 0, stamp)).unwrap_err(), "this file wasn't announced");

        fs::write(&path, "something else").unwrap();
        let now = FileStamp::from(&fs::metadata(&path).unwrap());
        assert_eq!(bench.run(read(0, 0, stamp)), Ok(FileReply::Changed(now)));
        let all = FileReply::Bytes(Bytes::from_static(b"something else"));
        assert_eq!(bench.run(read(0, 0, now)), Ok(all));
        bench.complete().unwrap();
        assert_eq!(bench.run(read(0, 0, now)), Ok(FileReply::Unannounced));
    }

    #[test]
    fn deleted_files_go_to_the_recycle_bin() {
        let mut bench = Bench::new();
        let homework = at(Folder::Documents, "Homework");
        bench.pc.files().put(&homework, "Rain.docx", "1").unwrap();
        let names = [r"Homework\Rain.docx", "Homework", "Gone.docx"];
        let files: Vec<String> = names.map(str::to_owned).to_vec();
        let delete = FileCommand::Delete { from: documents(), files };
        let problem =
            |file: &str, reason: &str| FileProblem { file: file.into(), reason: reason.into() };
        let problems = vec![
            problem("Homework", "Homework isn't a file"),
            problem("Gone.docx", "Gone.docx can't be found here"),
        ];
        assert_eq!(bench.run(delete.clone()), Ok(FileReply::Deleted { gone: 1, problems }));
        assert_eq!(bench.pc.files().recycled(), ["Rain.docx"]);
        let deleted =
            Deed::Deleted { name: "Rain.docx".into(), count: 1, folder: "Documents".into() };
        assert_eq!(bench.deeds(), from_ref(&deleted));
        // Nothing happened this time, so there is nothing to tell.
        assert!(matches!(bench.run(delete), Ok(FileReply::Deleted { gone: 0, .. })));
        assert_eq!(bench.deeds(), [deleted]);
    }

    #[test]
    fn what_nobody_asked_for_in_a_week_is_thrown_away() {
        let mut bench = Bench::new();
        let incoming = bench.worker.disk.incoming().unwrap();
        fs::create_dir_all(&incoming).unwrap();
        for (name, days) in [("old.part", 8), ("new.part", 6)] {
            let open = File::create(incoming.join(name)).unwrap();
            let age = Duration::from_secs(days * 24 * 3600);
            open.set_modified(std::time::SystemTime::now() - age).unwrap();
        }
        bench.announce(IfThere::KeepBoth, Afterwards::Nothing);
        assert!(!incoming.join("old.part").exists() && incoming.join("new.part").exists());
    }

    #[test]
    fn patterns_fit_as_they_do_in_windows() {
        let fits = |name: &str, pattern: &str| fits(&lowered(name), &lowered(pattern));
        for (name, pattern) in [
            ("Plan.docx", "plan"),
            ("Plan.docx", "*.docx"),
            ("Plan.docx", "p?an.*"),
            ("Plan", "*.*"),
            ("Plan.docx", "*"),
            ("aXbXc", "a*b*c"),
            ("aabab", "*ab"),
            ("ÜBUNG 1.odt", "übung*"),
        ] {
            assert!(fits(name, pattern), "{name} {pattern}");
        }
        for (name, pattern) in [
            ("Plan.docx", "*.doc"),
            ("Plan.docx", "?lan"),
            ("Plan.docx", "plans"),
            ("ab", "a?b"),
            ("", "?"),
        ] {
            assert!(!fits(name, pattern), "{name} {pattern}");
        }
    }
}
