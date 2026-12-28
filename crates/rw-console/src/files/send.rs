//! Sends files to a student PC.

use std::{
    cell::RefCell,
    collections::{HashSet, VecDeque},
    fs::{self, File},
    io::{self, ErrorKind, Read},
    os::windows::fs::{FileExt, MetadataExt},
    path::{Path, PathBuf},
    sync::Arc,
};

use bytes::Bytes;
use rw_proto::{
    Reply,
    files::{
        Afterwards, Delivery, FileCommand, FileProblem, FileReply, FileStamp, NewFile, PART_SIZE,
        is_clean_path,
    },
};
use rw_store::{is_from_internet, with_free_name};
use sha2::{Digest, Sha256};
use tokio::{sync::OnceCell, task::spawn_blocking};

use super::{AHEAD, Halt, HandOut, Visit, check, explain, name_of, nonsense};
use crate::session::Answer;

/// More than this is most likely a mistake.
const MOST_SENT: usize = 20_000;
const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;

/// Everything that is to be sent, as it was when the first PC got its turn.
pub(super) struct Load {
    /// The first file or folder that was chosen and can be sent.
    pub(super) name: String,
    /// How many were chosen.
    items: usize,
    /// Folders that were chosen as a whole.
    tops: Vec<String>,
    /// Folders without anything in them.
    empty: Vec<String>,
    pub(super) files: Vec<Item>,
    pub(super) bytes: u64,
    /// What can't be sent at all.
    pub(super) problems: Vec<FileProblem>,
}

pub(super) struct Item {
    path: PathBuf,
    pub(super) file: NewFile,
    hash: OnceCell<Result<[u8; 32], String>>,
}

impl Load {
    pub(super) async fn read(items: Vec<PathBuf>) -> Result<Self, String> {
        let read = move || Self::read_now(&items);
        spawn_blocking(read).await.unwrap_or_else(|error| Err(error.to_string()))
    }

    fn read_now(items: &[PathBuf]) -> Result<Self, String> {
        let mut load = Self {
            name: String::new(),
            items: items.len(),
            tops: Vec::new(),
            empty: Vec::new(),
            files: Vec::new(),
            bytes: 0,
            problems: Vec::new(),
        };
        let taken = RefCell::new(HashSet::new());
        for item in items {
            let Some(name) = item.file_name() else {
                let reason = "a whole drive can't be handed out".into();
                load.problems.push(FileProblem { file: item.display().to_string(), reason });
                continue;
            };
            // Two folders on this PC may have files with the same name.
            let name = with_free_name(Path::new(name), |name| {
                let is_new = taken.borrow_mut().insert(name.to_string_lossy().to_lowercase());
                if is_new { Ok(()) } else { Err(ErrorKind::AlreadyExists.into()) }
            });
            let facts = name.and_then(|name| Ok((name, fs::metadata(item)?)));
            match facts {
                Ok((name, facts)) => load.take_in(item, String::new(), &name, &facts)?,
                Err(error) => load.leave_out(name_of(item), &error),
            }
        }
        Ok(load)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.files.is_empty() && self.tops.is_empty()
    }

    fn name_after(&mut self, first: &str) {
        if self.name.is_empty() {
            self.name = first.to_owned();
        }
    }

    fn leave_out(&mut self, file: String, error: &io::Error) {
        let reason = explain(error, "it");
        self.problems.push(FileProblem { file, reason });
    }

    /// Takes in a file, or a folder with everything in it. `folder` is where it goes.
    fn take_in(
        &mut self,
        path: &Path,
        folder: String,
        name: &Path,
        facts: &fs::Metadata,
    ) -> Result<(), String> {
        let mut waiting =
            VecDeque::from([(path.to_owned(), folder, name.to_owned(), facts.clone())]);
        while let Some((path, folder, name, facts)) = waiting.pop_front() {
            let shown = name.to_string_lossy();
            let below = if folder.is_empty() {
                shown.clone().into_owned()
            } else {
                format!("{folder}\\{shown}")
            };
            if name.to_str().is_none() || !is_clean_path(&below) {
                let reason = "Windows can't keep a file with this name on another PC".into();
                self.problems.push(FileProblem { file: below, reason });
                continue;
            }
            if facts.is_file() {
                if self.files.len() >= MOST_SENT {
                    return Err(format!("there are more than {MOST_SENT} files in there"));
                }
                let (stamp, from_internet) = (FileStamp::from(&facts), is_from_internet(&path));
                self.bytes += stamp.size;
                self.name_after(&below);
                let file = NewFile { folder, name: shown.into_owned(), stamp, from_internet };
                self.files.push(Item { path, file, hash: OnceCell::new() });
                continue;
            }
            let entries = match fs::read_dir(&path) {
                Ok(entries) => entries,
                Err(error) => {
                    self.leave_out(below, &error);
                    continue;
                }
            };
            let mut is_empty = true;
            for entry in entries {
                let entry = entry.and_then(|entry| Ok((entry.metadata()?, entry)));
                let (facts, entry) = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        self.leave_out(below.clone(), &error);
                        continue;
                    }
                };
                // Links lead elsewhere, or in circles.
                let is_hidden = facts.file_attributes() & HIDDEN_OR_SYSTEM != 0;
                if !is_hidden && !facts.file_type().is_symlink() {
                    is_empty = false;
                    waiting.push_back((
                        entry.path(),
                        below.clone(),
                        entry.file_name().into(),
                        facts,
                    ));
                }
            }
            if is_empty && !folder.is_empty() {
                self.empty.push(below.clone());
            }
            if folder.is_empty() {
                self.name_after(&below);
                self.tops.push(below);
            }
        }
        Ok(())
    }
}

/// How many files stand behind a file or folder on this PC, and how many bytes. It may
/// take a while.
pub fn measure(item: &Path) -> Result<(usize, u64), String> {
    let load = Load::read_now(&[item.to_owned()])?;
    match load.problems.first() {
        Some(problem) if load.is_empty() => Err(problem.reason.clone()),
        _ => Ok((load.files.len(), load.bytes)),
    }
}

/// A file that is being read, for as long as nobody changes it.
#[derive(Clone)]
struct Source {
    open: Arc<File>,
    stamp: FileStamp,
}

impl Source {
    fn check(&self) -> Result<(), String> {
        let now = self.open.metadata().map_err(|error| explain(&error, "it"))?;
        if FileStamp::from(&now) == self.stamp {
            return Ok(());
        }
        Err("it has changed on your PC since you handed it out".into())
    }

    /// The next part of it.
    async fn read(&self, offset: u64) -> Result<Bytes, String> {
        let source = self.clone();
        let read = move || {
            source.check()?;
            let wanted = part_size(source.stamp, offset);
            let (mut bytes, mut have) = (vec![0; wanted], 0);
            while have < wanted {
                let read = source.open.seek_read(&mut bytes[have..], offset + have as u64);
                match read.map_err(|error| explain(&error, "it"))? {
                    0 => return Err("it couldn't be read to the end".into()),
                    read => have += read,
                }
            }
            Ok(Bytes::from(bytes))
        };
        spawn_blocking(read).await.unwrap_or_else(|error| Err(error.to_string()))
    }
}

/// How much of a file comes next.
pub(super) fn part_size(stamp: FileStamp, offset: u64) -> usize {
    stamp.size.saturating_sub(offset).min(PART_SIZE as u64) as usize
}

impl Item {
    async fn open(&self) -> Result<Source, String> {
        let (path, stamp) = (self.path.clone(), self.file.stamp);
        let open = move || {
            let open = File::open(&path).map_err(|error| explain(&error, "it"))?;
            Ok(Source { open: Arc::new(open), stamp })
        };
        spawn_blocking(open).await.unwrap_or_else(|error| Err(error.to_string()))
    }

    /// The same for all PCs, so it is worked out only once.
    async fn hash(&self) -> Result<[u8; 32], String> {
        let hash = || async {
            let source = self.open().await?;
            let hash = move || {
                let (mut open, mut hash) = (&*source.open, Sha256::new());
                let mut buffer = vec![0; 1024 * 1024];
                loop {
                    match open.read(&mut buffer).map_err(|error| explain(&error, "it"))? {
                        0 => return source.check().map(|()| hash.finalize().into()),
                        read => hash.update(&buffer[..read]),
                    }
                }
            };
            spawn_blocking(hash).await.unwrap_or_else(|error| Err(error.to_string()))
        };
        self.hash.get_or_init(hash).await.clone()
    }
}

impl Visit<'_> {
    pub(super) async fn send(&self, wanted: &HandOut, load: &Load) -> Result<(), Halt> {
        let id = self.task.job.id;
        let open = self.task.with(|side| side.open(load.files.len()))?;
        let is_single = load.files.len() == 1 && load.tops.is_empty();
        let then = match wanted.then {
            Afterwards::OpenFile if !is_single => Afterwards::ShowFolder,
            then => then,
        };
        let delivery = Delivery {
            id,
            to: wanted.to.clone(),
            if_there: wanted.if_there,
            then,
            name: load.name.clone(),
            items: load.items as u32,
            files: open.len() as u32,
            bytes: open.iter().map(|&at| load.files[at].file.stamp.size).sum(),
        };
        check(self.ask(FileCommand::Deliver(delivery)).await)?;
        for top in &load.tops {
            if self.task.with(|side| side.names.contains_key(top))? {
                continue;
            }
            let make = FileCommand::MakeFolder { id, path: top.clone(), fresh: true };
            let Reply::Files(FileReply::Placed(name)) = check(self.ask(make).await)? else {
                return Err(nonsense());
            };
            self.task.with(|side| side.names.insert(top.clone(), name))?;
        }
        for folder in &load.empty {
            let path = self.renamed(folder)?;
            check(self.ask(FileCommand::MakeFolder { id, path, fresh: false }).await)?;
        }

        let mut window = VecDeque::new();
        for at in open {
            let item = &load.files[at];
            let file = NewFile { folder: self.renamed(&item.file.folder)?, ..item.file.clone() };
            if item.file.stamp.size > PART_SIZE as u64 {
                self.await_answers(&mut window, load, 0).await?;
                self.note(at, item, self.send_large(item, file).await)?;
                continue;
            }
            self.await_answers(&mut window, load, AHEAD - 1).await?;
            match self.read(item).await {
                Err(halt) => self.note(at, item, Err(halt))?,
                Ok(bytes) => {
                    window.push_back((at, self.ask(FileCommand::Put { id, file, bytes })));
                }
            }
        }
        self.await_answers(&mut window, load, 0).await?;

        // This is also when something is opened. The files are there even if it isn't.
        match check(self.ask(FileCommand::Complete(id)).await) {
            Err(Halt::File(reason) | Halt::Failed(reason)) => {
                let file = load.name.clone();
                self.task.with(|side| side.progress.problems.push(FileProblem { file, reason }))
            }
            Err(halt) => Err(halt),
            Ok(_) => Ok(()),
        }
    }

    /// The way to something below a folder that may have another name there.
    fn renamed(&self, path: &str) -> Result<String, Halt> {
        let (top, rest) = path.split_at(path.find('\\').unwrap_or(path.len()));
        let name = self.task.with(|side| side.names.get(top).cloned())?;
        Ok(name.unwrap_or_else(|| top.to_owned()) + rest)
    }

    /// Waits for the oldest answers until only `left` are missing.
    async fn await_answers(
        &self,
        window: &mut VecDeque<(usize, Answer)>,
        load: &Load,
        left: usize,
    ) -> Result<(), Halt> {
        while window.len() > left
            && let Some((at, answer)) = window.pop_front()
        {
            self.note(at, &load.files[at], check(answer.await))?;
        }
        Ok(())
    }

    /// Notes what became of a file.
    fn note(&self, at: usize, item: &Item, result: Result<Reply, Halt>) -> Result<(), Halt> {
        let size = item.file.stamp.size;
        match result {
            Ok(Reply::Files(FileReply::Placed(_))) => self.task.settle(at, size, false),
            Ok(Reply::Files(FileReply::Kept)) => self.task.settle(at, size, true),
            Ok(_) => Err(nonsense()),
            Err(Halt::File(reason)) => self.task.give_up(at, size, item.file.path(), reason),
            Err(halt) => Err(halt),
        }
    }

    /// Reads a small file whole.
    async fn read(&self, item: &Item) -> Result<Bytes, Halt> {
        let bytes = item.open().await.map_err(Halt::File)?.read(0).await.map_err(Halt::File)?;
        self.task.shared.moves.throttle.pass(bytes.len()).await;
        Ok(bytes)
    }

    /// Sends a file in parts, from wherever an earlier attempt has ended.
    async fn send_large(&self, item: &Item, file: NewFile) -> Result<Reply, Halt> {
        let (id, size) = (self.task.job.id, item.file.stamp.size);
        let source = item.open().await.map_err(Halt::File)?;
        for _ in 0..2 {
            let offer = FileCommand::Offer { id, file: file.clone() };
            let mut offset = match check(self.ask(offer).await)? {
                Reply::Files(FileReply::Ready { have }) => have,
                reply => return Ok(reply),
            };
            self.task.got_to(offset)?;
            let mut window: VecDeque<Answer> = VecDeque::new();
            loop {
                if offset < size && window.len() < AHEAD {
                    let bytes = source.read(offset).await.map_err(Halt::File)?;
                    self.task.shared.moves.throttle.pass(bytes.len()).await;
                    let end = offset + bytes.len() as u64;
                    window.push_back(self.ask(FileCommand::Part { id, offset, bytes }));
                    offset = end;
                    continue;
                }
                let Some(answer) = window.pop_front() else { break };
                let Reply::Files(FileReply::Ready { have }) = check(answer.await)? else {
                    return Err(nonsense());
                };
                self.task.got_to(have)?;
            }
            let hash = item.hash().await.map_err(Halt::File)?;
            match check(self.ask(FileCommand::Finish { id, hash }).await)? {
                // Perhaps what was there from an earlier time didn't belong to this file.
                Reply::Files(FileReply::Damaged) => {}
                reply => return Ok(reply),
            }
        }
        Err(Halt::File("it arrived damaged twice".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(items: &[PathBuf]) -> Load {
        Load::read_now(items).unwrap()
    }

    fn paths(load: &Load) -> Vec<String> {
        let mut paths: Vec<_> = load.files.iter().map(|item| item.file.path()).collect();
        paths.sort();
        paths
    }

    #[test]
    fn folders_are_taken_in_with_everything_in_them() {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join("Project");
        fs::create_dir_all(project.join("Pictures").join("Raw")).unwrap();
        fs::create_dir(project.join("Results")).unwrap();
        fs::write(project.join("Plan.docx"), "plan").unwrap();
        fs::write(project.join("Pictures").join("Raw").join("Map.png"), "a map").unwrap();
        let note = home.path().join("Note.txt");
        fs::write(&note, "").unwrap();

        let load = read(&[project, note.clone()]);
        assert_eq!(
            paths(&load),
            ["Note.txt", r"Project\Pictures\Raw\Map.png", r"Project\Plan.docx"]
        );
        assert_eq!((load.name.as_str(), load.items, load.bytes), ("Project", 2, 9));
        assert_eq!(read(&[home.path().join("Missing.txt"), note]).name, "Note.txt");
        assert_eq!(
            (load.tops.as_slice(), load.empty.as_slice()),
            (["Project".to_owned()].as_slice(), [r"Project\Results".to_owned()].as_slice())
        );
        assert_eq!(load.problems, []);
    }

    #[test]
    fn the_same_name_from_two_folders_is_kept_apart() {
        let home = tempfile::tempdir().unwrap();
        let make = |folder: &str, name: &str| {
            fs::create_dir_all(home.path().join(folder)).unwrap();
            let path = home.path().join(folder).join(name);
            fs::write(&path, folder).unwrap();
            path
        };
        let load = read(&[make("8A", "Plan.docx"), make("8B", "PLAN.docx"), make("8C", "Map.png")]);
        assert_eq!(paths(&load), ["Map.png", "PLAN (2).docx", "Plan.docx"]);
    }

    #[test]
    fn what_cannot_be_sent_does_not_stop_the_others() {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join("Project");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("Plan.docx"), "plan").unwrap();
        // Only programs that go around the usual rules can make such a name.
        let odd = PathBuf::from(format!(r"\\?\{}\ends with a dot.", project.display()));
        fs::write(&odd, "odd").unwrap();
        let missing = home.path().join("Missing.txt");

        let load = read(&[project, missing, PathBuf::from(r"C:\")]);
        fs::remove_file(odd).unwrap();
        assert_eq!(paths(&load), [r"Project\Plan.docx"]);
        let files: Vec<_> = load.problems.iter().map(|problem| &*problem.file).collect();
        assert_eq!(files, [r"Project\ends with a dot.", "Missing.txt", r"C:\"]);
        assert_eq!(load.problems[1].reason, "it can't be found on your PC");
        assert!(!load.is_empty());
        assert!(read(&[home.path().join("Missing.txt")]).is_empty());
    }

    #[test]
    fn hidden_files_stay_here() {
        use std::os::windows::fs::OpenOptionsExt;
        const HIDDEN: u32 = 0x2;
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join("Project");
        fs::create_dir(&project).unwrap();
        let hidden = project.join("desktop.ini");
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .attributes(HIDDEN)
            .open(&hidden)
            .unwrap();
        let load = read(&[project]);
        assert_eq!((paths(&load).len(), load.tops.len(), load.is_empty()), (0, 1, false));
        // Whoever chooses one on purpose gets it.
        assert_eq!(paths(&read(&[hidden])), ["desktop.ini"]);
    }
}
