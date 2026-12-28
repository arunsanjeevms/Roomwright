//! Copies files from a student PC.

use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

use bytes::Bytes;
use rw_proto::{
    Reply,
    files::{FileCommand, FileReply, FileStamp, safe_name},
};
use rw_store::{file_name, mark_from_internet, move_over, reserve_name};
use tokio::task::spawn_blocking;

use super::{
    AHEAD, Collection, Halt, Pickup, Sorting, Visit, check, explain, fitting, nonsense,
    send::part_size,
};
use crate::session::Answer;

/// How often a file is read again because the student has changed it.
const MOST_ROUNDS: usize = 3;

/// A file that is being collected. Unless it's finished, nothing of it stays.
pub(super) struct Download {
    /// The position in the list of files.
    at: usize,
    stamp: FileStamp,
    part: PathBuf,
    open: Option<File>,
    have: u64,
}

impl Download {
    fn start(at: usize, stamp: FileStamp, target: &Path) -> io::Result<Self> {
        if let Some(folder) = target.parent() {
            fs::create_dir_all(folder)?;
        }
        let mut name = target.as_os_str().to_owned();
        name.push(".part");
        let part = reserve_name(Path::new(&name))?;
        let open = fs::OpenOptions::new().write(true).open(&part)?;
        Ok(Self { at, stamp, part, open: Some(open), have: 0 })
    }

    fn go_on(&mut self, offset: u64, bytes: &[u8], target: &Path) -> io::Result<()> {
        let open = self.open.as_mut().filter(|_| offset == self.have);
        open.ok_or(ErrorKind::InvalidData)?.write_all(bytes)?;
        self.have += bytes.len() as u64;
        if self.have < self.stamp.size {
            return Ok(());
        }
        // Nobody knows what a student has on their drive. Windows and Office are careful
        // with files that have this mark.
        mark_from_internet(&self.part);
        if let Some(open) = self.open.take() {
            open.set_modified(self.stamp.time())?;
        }
        let target = reserve_name(target)?;
        move_over(&self.part, &target).inspect_err(|_| {
            let _ = fs::remove_file(&target);
        })
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        self.open = None;
        let _ = fs::remove_file(&self.part);
    }
}

/// Where a collected file goes. Its path comes from a student PC, so nothing in it may
/// lead out of the folder.
fn target(wanted: &Collection, pickup: &Pickup, path: &str) -> PathBuf {
    let label = file_name(&pickup.label);
    let mut parts = path.split(['\\', '/']).filter(|part| !part.is_empty()).map(safe_name);
    match wanted.sorting {
        Sorting::Folders => {
            let mut target = wanted.into.join(label);
            target.extend(parts);
            target
        }
        Sorting::Together => {
            wanted.into.join(format!("{label} - {}", parts.next_back().unwrap_or_default()))
        }
    }
}

/// If this PC can't save one file, it often can't save any.
fn in_words(error: &io::Error, folder: &Path) -> Halt {
    let reason = explain(error, &folder.display().to_string());
    match error.kind() {
        ErrorKind::StorageFull
        | ErrorKind::QuotaExceeded
        | ErrorKind::PermissionDenied
        | ErrorKind::ReadOnlyFilesystem
        | ErrorKind::NotFound => Halt::Failed(reason),
        _ => Halt::File(reason),
    }
}

impl Visit<'_> {
    pub(super) async fn collect(&self, wanted: &Collection, pickup: &Pickup) -> Result<(), Halt> {
        for _ in 0..MOST_ROUNDS {
            let open = self.task.with(|side| side.open(pickup.files.len()))?;
            let mut open = &*open;
            while !open.is_empty() {
                let paths = open.iter().map(|&at| &*pickup.files[at].path);
                let (batch, others) = open.split_at(fitting(paths).max(1));
                self.collect_some(wanted, pickup, batch).await?;
                open = others;
            }
        }
        for at in self.task.with(|side| side.open(pickup.files.len()))? {
            let file = &pickup.files[at];
            let reason = "it keeps changing, so it may be in use".into();
            self.task.give_up(at, file.stamp.size, file.path.clone(), reason)?;
        }
        // Everything is here, so it doesn't matter whether the PC still is.
        let _ = self.ask(FileCommand::Complete(self.task.job.id)).await;
        Ok(())
    }

    /// Collects as many files as one command can name.
    async fn collect_some(
        &self,
        wanted: &Collection,
        pickup: &Pickup,
        batch: &[usize],
    ) -> Result<(), Halt> {
        let (task, id) = (self.task, self.task.job.id);
        let files = batch.iter().map(|&at| pickup.files[at].path.clone()).collect();
        check(self.ask(FileCommand::Take { id, from: wanted.from.clone(), files }).await)?;

        let (stamps, halfway) = task.with(|side| {
            let stamp = |at: &usize| side.changed.get(at).copied();
            let stamps = batch.iter().map(|at| stamp(at).unwrap_or(pickup.files[*at].stamp));
            (stamps.collect::<Vec<_>>(), side.halfway.take())
        })?;
        // The one that was interrupted goes on where it was, if it's still the same.
        let mut half = halfway.filter(|half| half.at == batch[0] && half.stamp == stamps[0]);
        let mut window: VecDeque<(usize, u64, Answer)> = VecDeque::new();
        // The place in the batch and in that file. An empty file is read once as well,
        // because it may not be empty or there any more.
        let (mut next, mut offset) = (0, half.as_ref().map_or(0, |half| half.have));
        // Answers come in order, so there is never more than one file to skip.
        let mut skipped = None;
        loop {
            while window.len() < AHEAD && next < batch.len() {
                if skipped != Some(next) {
                    let (stamp, size) = (stamps[next], part_size(stamps[next], offset));
                    task.shared.moves.throttle.pass(size).await;
                    let read = FileCommand::Read { id, file: next as u32, offset, stamp };
                    window.push_back((next, offset, self.ask(read)));
                    offset += size as u64;
                    if offset < stamp.size {
                        continue;
                    }
                }
                (next, offset) = (next + 1, 0);
            }
            let Some((place, offset, answer)) = window.pop_front() else { return Ok(()) };
            let (at, stamp) = (batch[place], stamps[place]);
            let file = &pickup.files[at];
            let answer = check(answer.await);
            if skipped == Some(place) && !matches!(answer, Err(Halt::Away | Halt::Forgotten)) {
                continue;
            }
            let expected = part_size(stamp, offset);
            let result = match answer {
                Ok(Reply::Files(FileReply::Bytes(bytes))) if bytes.len() == expected => {
                    let begun = half.take();
                    save(wanted, pickup, at, stamp, offset, bytes, begun).await
                }
                Ok(Reply::Files(FileReply::Bytes(_))) => {
                    Err(Halt::File("it couldn't be read to the end".into()))
                }
                Ok(Reply::Files(FileReply::Changed(now))) => {
                    task.with(|side| side.changed.insert(at, now))?;
                    task.got_to(0)?;
                    (half, skipped) = (None, Some(place));
                    continue;
                }
                Ok(_) => Err(nonsense()),
                Err(halt) => Err(halt),
            };
            match result {
                Ok(saved) if saved.have >= stamp.size => {
                    task.settle(at, file.stamp.size, false)?;
                }
                Ok(saved) => {
                    task.got_to(saved.have)?;
                    half = Some(saved);
                }
                Err(Halt::File(reason)) => {
                    task.give_up(at, file.stamp.size, file.path.clone(), reason)?;
                    (half, skipped) = (None, Some(place));
                }
                Err(halt) => {
                    task.with(|side| side.halfway = half)?;
                    return Err(halt);
                }
            }
        }
    }
}

/// Adds a part to its file on this PC.
async fn save(
    wanted: &Collection,
    pickup: &Pickup,
    at: usize,
    stamp: FileStamp,
    offset: u64,
    bytes: Bytes,
    begun: Option<Download>,
) -> Result<Download, Halt> {
    let target = target(wanted, pickup, &pickup.files[at].path);
    let save = move || -> io::Result<Download> {
        let mut half = match begun {
            Some(half) if half.at == at => half,
            _ => Download::start(at, stamp, &target)?,
        };
        half.go_on(offset, &bytes, &target)?;
        Ok(half)
    };
    let saved = spawn_blocking(save).await.map_err(|error| Halt::Failed(error.to_string()))?;
    saved.map_err(|error| in_words(&error, &wanted.into))
}

#[cfg(test)]
mod tests {
    use rw_proto::{PublicKey, files::Location};

    use super::*;

    fn collection(sorting: Sorting) -> (Collection, Pickup) {
        let into = PathBuf::from(r"C:\Collected");
        let wanted = Collection { from: Location::default(), pickups: vec![], into, sorting };
        let label = "Amira / 8B".to_owned();
        (wanted, Pickup { pc: PublicKey([1; 32]), label, user: "amira".into(), files: vec![] })
    }

    #[test]
    fn collected_files_are_sorted_by_student() {
        let path = r"Homework\Rain\Plan.docx";
        let (wanted, pickup) = collection(Sorting::Folders);
        let expected = Path::new(r"C:\Collected\Amira _ 8B\Homework\Rain\Plan.docx");
        assert_eq!(target(&wanted, &pickup, path), expected);
        let (wanted, pickup) = collection(Sorting::Together);
        let expected = Path::new(r"C:\Collected\Amira _ 8B - Plan.docx");
        assert_eq!(target(&wanted, &pickup, path), expected);
    }

    #[test]
    fn no_path_from_a_student_pc_leads_out_of_the_folder() {
        let hostile = [
            r"..\..\Windows\evil.dll",
            r"C:\Windows\evil.dll",
            r"\\server\share\evil.dll",
            "/etc/passwd",
            "a.txt:stream",
            r"\\?\C:\evil",
            r"NUL",
            "",
            r"\\\",
            "..",
        ];
        for sorting in [Sorting::Folders, Sorting::Together] {
            let (wanted, pickup) = collection(sorting);
            for path in hostile {
                let target = target(&wanted, &pickup, path);
                let inside = target.strip_prefix(&wanted.into).expect(path);
                let is_plain = |part| matches!(part, std::path::Component::Normal(_));
                assert!(inside.components().all(is_plain), "{path}: {target:?}");
                assert!(!inside.to_string_lossy().contains(':'), "{path}: {target:?}");
            }
        }
    }

    #[test]
    fn half_a_file_leaves_nothing_behind() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("Amira").join("Plan.docx");
        let stamp = FileStamp { size: 8, modified: 17_000_000_000_000_000 };
        let count = || fs::read_dir(target.parent().unwrap()).unwrap().count();
        let mut half = Download::start(0, stamp, &target).unwrap();
        half.go_on(0, b"rain", &target).unwrap();
        assert_eq!(count(), 1);
        // A part that is missing can't be made up for later.
        half.go_on(6, b"ow", &target).unwrap_err();
        drop(half);
        assert_eq!(count(), 0);

        for expected in ["Plan.docx", "Plan (2).docx"] {
            let mut whole = Download::start(0, stamp, &target).unwrap();
            whole.go_on(0, b"rain", &target).unwrap();
            whole.go_on(4, b"bows", &target).unwrap();
            drop(whole);
            let path = target.with_file_name(expected);
            assert_eq!(fs::read(&path).unwrap(), b"rainbows");
            assert_eq!(FileStamp::from(&fs::metadata(&path).unwrap()), stamp);
            assert!(rw_store::is_from_internet(&path));
        }
        assert_eq!(count(), 2);
    }
}
