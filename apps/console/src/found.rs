//! What a search for files found on the students' PCs, put together into one list.

use jiff::{Timestamp, tz::TimeZone};
use rw_console::{Pickup, SearchEnd};
use rw_proto::{
    PublicKey,
    files::{FileProblem, FoundFile, amount},
};

use crate::{
    app::{capital, not_done},
    programs::some_of,
    ui::FoundRow,
};

struct Student {
    pc: PublicKey,
    name: String,
    files: Vec<Found>,
    /// How the search ended there, once it has.
    end: Option<Result<SearchEnd, String>>,
    /// Shows every file.
    is_open: bool,
}

struct Found {
    file: FoundFile,
    is_chosen: bool,
}

/// What is chosen to be collected or deleted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Chosen {
    pub files: usize,
    pub bytes: u64,
    pub students: usize,
}

/// What came of deleting files at one PC.
pub struct Deletion {
    pub pc: PublicKey,
    pub files: Vec<String>,
    pub result: Result<(usize, Vec<FileProblem>), String>,
}

#[derive(Default)]
pub struct FoundList {
    /// Counts the searches. What an earlier one says comes too late.
    search: u64,
    /// In the order of the desks.
    students: Vec<Student>,
    /// Something has just been done with the files, and whether that needs a look.
    news: Option<(String, bool)>,
}

impl FoundList {
    /// Starts anew with these PCs. The number belongs to every answer.
    pub fn begin(&mut self, asked: Vec<(PublicKey, String)>) -> u64 {
        let is_open = asked.len() == 1;
        let student = |(pc, name)| Student { pc, name, files: Vec::new(), end: None, is_open };
        let students = asked.into_iter().map(student).collect();
        *self = Self { search: self.search + 1, students, news: None };
        self.search
    }

    /// Forgets what was found, and whatever is still to come.
    pub fn clear(&mut self) {
        self.begin(Vec::new());
    }

    fn student(&mut self, search: u64, pc: &PublicKey) -> Option<&mut Student> {
        let is_current = self.search == search;
        self.students.iter_mut().find(|student| is_current && student.pc == *pc)
    }

    /// Takes in files as they turn up.
    pub fn found(&mut self, search: u64, pc: &PublicKey, files: Vec<FoundFile>) {
        if let Some(student) = self.student(search, pc) {
            student.files.extend(files.into_iter().map(|file| Found { file, is_chosen: true }));
        }
    }

    pub fn ended(&mut self, search: u64, pc: &PublicKey, end: Result<SearchEnd, String>) {
        let Some(student) = self.student(search, pc) else { return };
        if end.is_err() {
            // Nobody knows whose files they are.
            student.files.clear();
        }
        student.files.sort_by_cached_key(|found| found.file.path.to_lowercase());
        student.end = Some(end);
    }

    pub fn is_searching(&self) -> bool {
        self.students.iter().any(|student| student.end.is_none())
    }

    pub fn has_begun(&self) -> bool {
        !self.students.is_empty()
    }

    /// The list: every student, with their files below if someone wants to see them.
    pub fn rows(&self, now: Timestamp, zone: &TimeZone) -> Vec<FoundRow> {
        let mut rows = Vec::new();
        for student in &self.students {
            rows.push(student.row());
            if student.is_open {
                rows.extend(student.files.iter().map(|found| found.row(now, zone)));
            }
        }
        rows
    }

    /// Which student a row belongs to, and which of their files it is.
    fn at(&self, row: usize) -> Option<(usize, Option<usize>)> {
        let mut left = row;
        for (index, student) in self.students.iter().enumerate() {
            let Some(below) = left.checked_sub(1) else { return Some((index, None)) };
            let shown = if student.is_open { student.files.len() } else { 0 };
            if below < shown {
                return Some((index, Some(below)));
            }
            left = below - shown;
        }
        None
    }

    /// Chooses a file or all of a student's files, or lets go of them.
    pub fn choose(&mut self, row: usize) {
        let Some((student, file)) = self.at(row) else { return };
        let files = &mut self.students[student].files;
        match file {
            Some(file) => files[file].is_chosen = !files[file].is_chosen,
            None => {
                let all = files.iter().all(|found| found.is_chosen);
                files.iter_mut().for_each(|found| found.is_chosen = !all);
            }
        }
    }

    /// Shows or hides the files of a student.
    pub fn unfold(&mut self, row: usize) {
        if let Some((student, None)) = self.at(row) {
            let student = &mut self.students[student];
            student.is_open = !student.is_open;
        }
    }

    pub fn chosen(&self) -> Chosen {
        let mut chosen = Chosen::default();
        for student in &self.students {
            let files = student.files.iter().filter(|found| found.is_chosen);
            let before = chosen.files;
            for found in files {
                chosen.files += 1;
                // A student PC may claim anything.
                chosen.bytes = chosen.bytes.saturating_add(found.file.stamp.size);
            }
            chosen.students += usize::from(chosen.files > before);
        }
        chosen
    }

    /// The chosen files of everyone whose search is complete.
    pub fn pickups(&self) -> Vec<Pickup> {
        let pickup = |student: &Student| {
            let Some(Ok(end)) = &student.end else { return None };
            let files = student.files.iter().filter(|found| found.is_chosen);
            let files: Vec<FoundFile> = files.map(|found| found.file.clone()).collect();
            (!files.is_empty()).then(|| Pickup {
                pc: student.pc,
                label: student.name.clone(),
                user: end.user.clone(),
                files,
            })
        };
        self.students.iter().filter_map(pickup).collect()
    }

    /// Says what is going on with the files, until there is something else to say.
    pub fn say(&mut self, news: String) {
        self.news = Some((news, false));
    }

    /// Takes out what is gone, and remembers how it went.
    pub fn deleted(&mut self, deletions: Vec<Deletion>) {
        let (mut files, mut students, mut failed) = (0, 0, Vec::new());
        for Deletion { pc, files: wanted, result } in deletions {
            let Some(student) = self.students.iter_mut().find(|one| one.pc == pc) else { continue };
            match result {
                Ok((gone, problems)) => {
                    files += gone;
                    students += usize::from(gone > 0);
                    let stays = |path: &String| problems.iter().any(|one| one.file == *path);
                    student
                        .files
                        .retain(|one| !wanted.contains(&one.file.path) || stays(&one.file.path));
                    for FileProblem { file, reason } in problems {
                        failed.push((student.name.clone(), format!("{file}: {reason}")));
                    }
                }
                Err(reason) => failed.push((student.name.clone(), reason)),
            }
        }
        let mut news = match (files, students) {
            (0, _) => String::new(),
            (1, _) => "1 file is in the Recycle Bin now. ".to_owned(),
            (files, 1) => format!("{files} files are in the Recycle Bin now. "),
            (files, many) => format!("{files} files are in the Recycle Bins of {many} PCs now. "),
        };
        if !failed.is_empty() {
            news.push_str(&not_done(&failed));
        }
        self.news = Some((news.trim_end().to_owned(), !failed.is_empty()));
    }

    /// How far the search is or what came of it, and whether that needs a look.
    pub fn note(&self) -> (String, bool) {
        let asked = self.students.len();
        let heard = self.students.iter().filter(|student| student.end.is_some()).count();
        if asked == 0 {
            return (String::new(), false);
        }
        if heard < asked {
            return match asked {
                1 => ("Looking at the PC".into(), false),
                _ => (format!("Looking. {heard} of {asked} PCs are done"), false),
            };
        }
        if let Some(news) = &self.news {
            return news.clone();
        }
        let failed = |student: &Student| {
            let reason = student.end.as_ref()?.as_ref().err()?;
            Some((student.name.clone(), reason.clone()))
        };
        let failed: Vec<_> = self.students.iter().filter_map(failed).collect();
        if !failed.is_empty() {
            return (not_done(&failed), true);
        }
        let ends = || self.students.iter().filter_map(|one| one.end.as_ref()?.as_ref().ok());
        let cut = self.students.iter().zip(ends()).find(|(_, end)| end.is_cut);
        if let Some((student, _)) = cut {
            let name = &student.name;
            let files = student.files.len();
            let note = format!("{name} has more files than these {files}. Look for certain names");
            return (note, true);
        }
        let left_out: u32 = ends().map(|end| end.left_out).fold(0, u32::saturating_add);
        let note = self.summary();
        (
            match left_out {
                0 => note,
                1 => format!("{note} 1 file or folder couldn't be looked at."),
                more => format!("{note} {more} files or folders couldn't be looked at."),
            },
            left_out > 0,
        )
    }

    fn summary(&self) -> String {
        let files = || self.students.iter().flat_map(|student| &student.files);
        let bytes = files().map(|found| found.file.stamp.size).fold(0, u64::saturating_add);
        let empty: Vec<&str> = self
            .students
            .iter()
            .filter(|student| student.files.is_empty())
            .map(|student| student.name.as_str())
            .collect();
        let count = match files().count() {
            0 if self.students.len() == 1 => return "There is no such file.".into(),
            0 => return "Nobody has a file like that there.".into(),
            1 => "1 file".to_owned(),
            files => format!("{files} files"),
        };
        let size = amount(bytes);
        let have = match empty.len() {
            1 => "has",
            _ => "have",
        };
        match (self.students.len(), empty.as_slice()) {
            (1, _) => format!("{count}, {size}."),
            (all, []) => format!("{count} from all {all} students, {size}."),
            (all, empty) => {
                let (some, who) = (all - empty.len(), some_of(empty));
                let students = if some == 1 { "student" } else { "students" };
                format!("{count} from {some} {students}, {size}. {who} {have} none.")
            }
        }
    }
}

impl Student {
    fn row(&self) -> FoundRow {
        let files = self.files.len();
        let chosen = self.files.iter().filter(|found| found.is_chosen).count();
        let bytes = self.files.iter().map(|found| found.file.stamp.size);
        let size = amount(bytes.fold(0, u64::saturating_add));
        let (note, warns) = match &self.end {
            _ if files > 0 => {
                let names: Vec<&str> = self.files.iter().map(|found| found.file.name()).collect();
                (some_of(&names), false)
            }
            None => ("Looking…".into(), false),
            Some(Err(reason)) => (capital(reason), true),
            Some(Ok(_)) => ("Nothing found".into(), false),
        };
        FoundRow {
            name: self.name.as_str().into(),
            note: note.into(),
            size: match files {
                0 => "".into(),
                1 => format!("1 file, {size}").into(),
                files => format!("{files} files, {size}").into(),
            },
            is_student: true,
            is_open: self.is_open,
            chosen: if chosen == 0 { 0 } else { 1 + i32::from(chosen == files) },
            has_files: files > 0,
            warns,
        }
    }
}

impl Found {
    fn row(&self, now: Timestamp, zone: &TimeZone) -> FoundRow {
        let folder = self.file.path.rsplit_once('\\').map_or("", |(folder, _)| folder);
        let changed = changed(self.file.stamp.modified, now, zone);
        let note = match (folder, changed.as_str()) {
            ("", changed) => capital(changed),
            (folder, "") => folder.to_owned(),
            (folder, changed) => format!("{folder}, {changed}"),
        };
        FoundRow {
            name: self.file.name().into(),
            note: note.into(),
            size: amount(self.file.stamp.size).into(),
            is_student: false,
            is_open: false,
            chosen: if self.is_chosen { 2 } else { 0 },
            has_files: true,
            warns: false,
        }
    }
}

/// When a file was last changed, from steps of 100 nanoseconds since 1970.
fn changed(modified: i64, now: Timestamp, zone: &TimeZone) -> String {
    // A student PC may claim anything, also a time that doesn't exist.
    let Ok(at) = Timestamp::from_nanosecond(i128::from(modified) * 100) else {
        return String::new();
    };
    let (at, today) = (at.to_zoned_datetime(zone.clone()), now.to_zoned_datetime(zone.clone()));
    let format =
        if at.date() == today.date() { "changed today %H:%M" } else { "changed %-d %b %Y %H:%M" };
    at.strftime(format).to_string()
}

#[cfg(test)]
mod tests {
    use rw_proto::files::FileStamp;

    use super::*;

    const NOW: &str = "2026-12-28T10:00:00Z";

    fn pc(number: u8) -> PublicKey {
        PublicKey([number; 32])
    }

    fn file(path: &str, size: u64) -> FoundFile {
        let at: Timestamp = "2026-12-27T15:30:00Z".parse().unwrap();
        let modified = (at.as_nanosecond() / 100) as i64;
        FoundFile { path: path.into(), stamp: FileStamp { size, modified } }
    }

    fn end(user: &str) -> Result<SearchEnd, String> {
        Ok(SearchEnd { user: user.into(), ..SearchEnd::default() })
    }

    fn list(names: &[&str]) -> (FoundList, u64) {
        let mut list = FoundList::default();
        let asked = names.iter().zip(1..).map(|(name, number)| (pc(number), (*name).to_owned()));
        let search = list.begin(asked.collect());
        (list, search)
    }

    fn rows(list: &FoundList) -> Vec<(String, String)> {
        let rows = list.rows(NOW.parse().unwrap(), &TimeZone::UTC);
        rows.into_iter().map(|row| (row.name.into(), row.note.into())).collect()
    }

    #[test]
    fn students_and_their_files_are_put_together() {
        let (mut list, search) = list(&["Amira", "Ben", "Chloé"]);
        assert_eq!(list.note().0, "Looking. 0 of 3 PCs are done");
        assert!(list.is_searching());
        list.found(search, &pc(1), vec![file("Quiz.txt", 1000), file(r"Homework\Essay.txt", 24)]);
        list.ended(search, &pc(1), end("amira"));
        list.ended(search, &pc(2), end("ben"));
        assert_eq!(list.note().0, "Looking. 2 of 3 PCs are done");
        assert_eq!(rows(&list)[2], ("Chloé".into(), "Looking…".into()));
        list.found(search, &pc(3), vec![file("Quiz.txt", 1024)]);
        list.ended(search, &pc(3), end("chloe"));
        assert_eq!(list.note(), ("3 files from 2 students, 2.0 KB. Ben has none.".into(), false));
        assert_eq!(
            rows(&list),
            [
                ("Amira".into(), "Essay.txt and Quiz.txt".into()),
                ("Ben".into(), "Nothing found".into()),
                ("Chloé".into(), "Quiz.txt".into()),
            ]
        );

        list.unfold(0);
        let open = rows(&list);
        assert_eq!(open.len(), 5);
        assert_eq!(open[1], ("Essay.txt".into(), "Homework, changed 27 Dec 2026 15:30".into()));
        assert_eq!(open[2], ("Quiz.txt".into(), "Changed 27 Dec 2026 15:30".into()));
        assert_eq!(open[3].0, "Ben");

        // An earlier search has nothing to say any more.
        let next = list.begin(vec![(pc(1), "Amira".into())]);
        list.found(search, &pc(1), vec![file("Old.txt", 1)]);
        list.ended(search, &pc(1), Err("too late".into()));
        assert_eq!(list.note().0, "Looking at the PC");
        list.ended(next, &pc(1), end("amira"));
        assert_eq!(list.note().0, "There is no such file.");
    }

    #[test]
    fn only_what_is_chosen_is_collected() {
        let (mut list, search) = list(&["Amira", "Ben"]);
        list.found(search, &pc(1), vec![file("A.txt", 10), file("B.txt", 20), file("C.txt", 30)]);
        list.found(search, &pc(2), vec![file("A.txt", 5)]);
        list.ended(search, &pc(1), end("amira"));
        // Nobody knows yet whose files Ben's are.
        assert_eq!(list.pickups().len(), 1);
        list.ended(search, &pc(2), end("ben"));
        assert_eq!(list.chosen(), Chosen { files: 4, bytes: 65, students: 2 });

        list.unfold(0);
        list.choose(2);
        list.choose(4);
        let row = |list: &FoundList, at: usize| {
            list.rows(NOW.parse().unwrap(), &TimeZone::UTC)[at].chosen
        };
        assert_eq!([0, 1, 2, 4].map(|at| row(&list, at)), [1, 2, 0, 0]);
        assert_eq!(list.chosen(), Chosen { files: 2, bytes: 40, students: 1 });
        let pickups = list.pickups();
        assert_eq!((pickups.len(), pickups[0].user.as_str()), (1, "amira"));
        let paths: Vec<_> = pickups[0].files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["A.txt", "C.txt"]);

        // Some, then all, then none.
        list.choose(0);
        assert_eq!(row(&list, 0), 2);
        list.choose(0);
        assert_eq!((row(&list, 0), list.chosen().files), (0, 0));
        // Rows that don't exist do nothing.
        list.choose(17);
        list.unfold(17);
    }

    #[test]
    fn what_went_wrong_is_told() {
        let (mut list, search) = list(&["Amira", "Ben"]);
        list.found(search, &pc(1), vec![file("A.txt", 10)]);
        list.ended(search, &pc(1), Ok(SearchEnd { is_cut: true, ..SearchEnd::default() }));
        list.found(search, &pc(2), vec![file("A.txt", 10)]);
        list.ended(search, &pc(2), Err("the connection was lost".into()));
        assert_eq!(rows(&list)[1].1, "The connection was lost");
        assert_eq!(list.chosen().students, 1);
        let lost = "It didn't work for Ben: the connection was lost";
        assert_eq!(list.note(), (lost.into(), true));

        list.ended(search, &pc(2), Ok(SearchEnd { left_out: 2, ..SearchEnd::default() }));
        let cut = "Amira has more files than these 1. Look for certain names";
        assert_eq!(list.note(), (cut.into(), true));
        list.ended(search, &pc(1), end("amira"));
        let note = "1 file from 1 student, 10 bytes. Ben has none. 2 files or folders couldn't be \
                    looked at.";
        assert_eq!(list.note(), (note.into(), true));
    }

    #[test]
    fn deleted_files_leave_the_list_and_the_others_stay() {
        let (mut list, search) = list(&["Amira", "Ben", "Chloé"]);
        for (number, user) in [(1, "amira"), (2, "ben"), (3, "chloe")] {
            list.found(search, &pc(number), vec![file("A.txt", 10), file("B.txt", 20)]);
            list.ended(search, &pc(number), end(user));
        }
        let both = || vec!["A.txt".to_owned(), "B.txt".to_owned()];
        let deletion = |number, files, result| Deletion { pc: pc(number), files, result };
        let in_use = FileProblem { file: "B.txt".into(), reason: "it is open".into() };
        list.deleted(vec![
            deletion(1, both(), Ok((2, vec![]))),
            deletion(2, both(), Ok((1, vec![in_use]))),
            deletion(3, vec!["A.txt".into()], Err("nobody is signed in".into())),
        ]);
        let (note, warns) = list.note();
        assert!(note.starts_with("3 files are in the Recycle Bins of 2 PCs now. It didn't work"));
        assert!(warns && note.contains("B.txt: it is open"), "{note}");
        let left: Vec<usize> = list.students.iter().map(|student| student.files.len()).collect();
        assert_eq!(left, [0, 1, 2]);
        list.deleted(vec![deletion(3, both(), Ok((2, vec![])))]);
        assert_eq!(list.note(), ("2 files are in the Recycle Bin now.".into(), false));
    }
}
