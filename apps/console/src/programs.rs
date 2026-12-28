//! What runs on the students' PCs, put together into one list.

use std::collections::{BTreeMap, HashMap, HashSet};

use rw_proto::{PublicKey, RunningProgram};

use crate::{app::not_done, ui::ProgramRow};

type Answer = Result<Vec<RunningProgram>, String>;

/// One program on all the PCs that were asked.
struct Gathered<'a> {
    first: &'a RunningProgram,
    /// The names of the students who have it.
    names: Vec<&'a str>,
    windows: usize,
}

#[derive(Default)]
pub struct ProgramList {
    /// Whose PCs were asked, in the order of the desks.
    asked: Vec<(PublicKey, String)>,
    answers: HashMap<PublicKey, Answer>,
    /// Files of programs that were asked to close and are still there.
    stubborn: HashSet<String>,
    /// What came of closing something, and whether that needs a look.
    news: Option<(String, bool)>,
}

impl ProgramList {
    /// Starts anew with these PCs.
    pub fn new(asked: Vec<(PublicKey, String)>) -> Self {
        Self { asked, ..Self::default() }
    }

    pub fn pcs(&self) -> Vec<PublicKey> {
        self.asked.iter().map(|(pc, _)| *pc).collect()
    }

    /// Takes in what a PC says. It takes the place of what it said before.
    pub fn answered(&mut self, pc: PublicKey, answer: Answer) {
        // It may come late, when the list is about others already.
        if !self.asked.iter().any(|(asked, _)| *asked == pc) {
            return;
        }
        self.answers.insert(pc, answer);
        if self.answers.len() == self.asked.len() {
            let still_there: HashSet<String> =
                self.running().map(|(_, program)| key(&program.file)).collect();
            self.stubborn.retain(|file| still_there.contains(file));
        }
    }

    fn running(&self) -> impl Iterator<Item = (&str, &RunningProgram)> {
        self.asked.iter().flat_map(|(pc, name)| {
            let programs = self.answers.get(pc).and_then(|answer| answer.as_ref().ok());
            programs.into_iter().flatten().map(move |program| (name.as_str(), program))
        })
    }

    /// Whose PCs have it open.
    pub fn who_has(&self, file: &str) -> Vec<PublicKey> {
        let has = |answer: &Answer| {
            let programs = answer.as_ref().ok();
            programs.is_some_and(|all| all.iter().any(|program| key(&program.file) == key(file)))
        };
        self.pcs().into_iter().filter(|pc| self.answers.get(pc).is_some_and(has)).collect()
    }

    /// Takes in how closing a program went: how many copies are left at each PC, or
    /// why it didn't work.
    pub fn closed(&mut self, file: &str, results: Vec<(PublicKey, Result<u32, String>)>) {
        let program = self.running().find(|(_, program)| key(&program.file) == key(file));
        let name = program.map_or(file, |(_, program)| &program.name).to_owned();
        let (mut done, mut waiting, mut failed) = (Vec::new(), Vec::new(), Vec::new());
        for (pc, result) in results {
            let student = self.asked.iter().find(|(asked, _)| *asked == pc);
            let student = student.map(|(_, name)| name.clone()).unwrap_or_default();
            match result {
                Ok(0) => {
                    if let Some(Ok(programs)) = self.answers.get_mut(&pc) {
                        programs.retain(|program| key(&program.file) != key(file));
                    }
                    done.push(student);
                }
                Ok(_) => waiting.push(student),
                Err(reason) => failed.push((student, reason)),
            }
        }
        if waiting.is_empty() {
            self.stubborn.remove(&key(file));
        } else {
            self.stubborn.insert(key(file));
        }
        let news = match (waiting.as_slice(), failed.is_empty(), done.as_slice()) {
            ([], true, [only]) => format!("Closed {name} for {only}"),
            ([], true, many) => format!("Closed {name} for {} students", many.len()),
            ([], false, _) => not_done(&failed),
            ([only], ..) => {
                format!("{name} is still open. It may be asking {only} whether to save")
            }
            (many, ..) => format!(
                "{name} is still open on {} PCs. It may be asking the students whether to save",
                many.len()
            ),
        };
        self.news = Some((news, !waiting.is_empty() || !failed.is_empty()));
    }

    /// How far things are, and whether that needs a look. Empty if all is well.
    pub fn note(&self) -> (String, bool) {
        let (asked, heard) = (self.asked.len(), self.answers.len());
        if heard < asked {
            return match asked {
                1 => ("Asking the PC".into(), false),
                _ => (format!("{heard} of {asked} PCs have answered"), false),
            };
        }
        if let Some(news) = &self.news {
            return news.clone();
        }
        let silent = self.asked.iter().filter_map(|(pc, name)| {
            let reason = self.answers.get(pc)?.as_ref().err()?;
            Some((name.clone(), reason.clone()))
        });
        let silent: Vec<_> = silent.collect();
        if silent.is_empty() { (String::new(), false) } else { (not_done(&silent), true) }
    }

    /// The list. Usually it leaves out what works in the background.
    pub fn rows(&self, everything: bool) -> Vec<ProgramRow> {
        let mut gathered: BTreeMap<String, Gathered> = BTreeMap::new();
        for (name, program) in self.running() {
            let entry = gathered.entry(key(&program.file)).or_insert(Gathered {
                first: program,
                names: Vec::new(),
                windows: 0,
            });
            if entry.first.windows.is_empty() {
                entry.first = program;
            }
            entry.names.push(name);
            entry.windows += program.windows.len();
        }
        let mut list: Vec<Gathered> =
            gathered.into_values().filter(|one| everything || one.windows > 0).collect();
        // What people look at comes first, and among that what most of them have.
        list.sort_by_cached_key(|one| {
            let name = one.first.name.to_lowercase();
            (one.windows == 0, one.first.essential, usize::MAX - one.names.len(), name)
        });
        list.iter().map(|one| self.row(one)).collect()
    }

    fn row(&self, one: &Gathered) -> ProgramRow {
        let Gathered { first, names, windows } = one;
        let (note, amount) = if self.asked.len() == 1 {
            (titles(&first.windows), format!("{} MB", (first.memory_kb / 1024).max(1)))
        } else {
            let pcs = if names.len() == 1 { "1 PC".into() } else { format!("{} PCs", names.len()) };
            (some_of(names), pcs)
        };
        ProgramRow {
            name: first.name.as_str().into(),
            file: first.file.as_str().into(),
            note: note.into(),
            amount: amount.into(),
            essential: first.essential,
            stubborn: *windows == 0 || self.stubborn.contains(&key(&first.file)),
        }
    }
}

/// Windows doesn't care how a file's name is written.
fn key(file: &str) -> String {
    file.to_lowercase()
}

fn titles(windows: &[String]) -> String {
    match windows {
        [] => "Works in the background".into(),
        [only] => only.clone(),
        [first, others @ ..] => match others.len() {
            1 => format!("{first}, and 1 more window"),
            more => format!("{first}, and {more} more windows"),
        },
    }
}

pub(crate) fn some_of(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [first, second] => format!("{first} and {second}"),
        [first, second, third] => format!("{first}, {second} and {third}"),
        [first, second, others @ ..] => format!("{first}, {second} and {} more", others.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(name: &str, file: &str, window: &str) -> RunningProgram {
        RunningProgram {
            name: name.into(),
            file: file.into(),
            windows: (!window.is_empty()).then(|| window.into()).into_iter().collect(),
            memory_kb: 96 * 1024,
            essential: false,
        }
    }

    fn pc(number: u8) -> PublicKey {
        PublicKey([number; 32])
    }

    fn names(rows: &[ProgramRow]) -> Vec<&str> {
        rows.iter().map(|row| row.name.as_str()).collect()
    }

    #[test]
    fn what_many_use_comes_first() {
        let asked = [(1, "Amira"), (2, "Ben"), (3, "Chloé"), (4, "Dev")];
        let mut list = ProgramList::new(asked.map(|(n, name)| (pc(n), name.to_owned())).to_vec());
        assert_eq!(list.note().0, "0 of 4 PCs have answered");
        let writer = || program("Writer", "writer.exe", "Essay");
        let shell = RunningProgram { essential: true, ..program("Desktop", "desktop.exe", "") };
        list.answered(pc(1), Ok(vec![program("Game", "GAME.exe", "Level 3"), shell.clone()]));
        list.answered(pc(2), Ok(vec![writer(), program("Backup", "backup.exe", "")]));
        list.answered(pc(3), Ok(vec![writer(), program("Game", "game.exe", "Level 1")]));
        assert_eq!(list.note().0, "3 of 4 PCs have answered");
        list.answered(pc(4), Ok(vec![writer(), shell]));
        assert_eq!(list.note(), (String::new(), false));

        let rows = list.rows(false);
        assert_eq!(names(&rows), ["Writer", "Game"]);
        assert_eq!(
            (rows[0].note.as_str(), rows[0].amount.as_str()),
            ("Ben, Chloé and Dev", "3 PCs")
        );
        assert_eq!(rows[1].note, "Amira and Chloé");
        let rows = list.rows(true);
        assert_eq!(names(&rows), ["Writer", "Game", "Backup", "Desktop"]);
        assert!(rows[2].stubborn && rows[3].essential, "without a window nothing can ask");
        assert_eq!(list.who_has("game.EXE"), [pc(1), pc(3)]);

        // Someone who isn't asked any more.
        list.answered(pc(9), Ok(vec![program("Chat", "chat.exe", "Hi")]));
        assert_eq!(list.rows(true).len(), 4);
    }

    #[test]
    fn a_single_pc_is_shown_in_detail() {
        let mut list = ProgramList::new(vec![(pc(1), "Amira".into())]);
        assert_eq!(list.note().0, "Asking the PC");
        let mut browser = program("Browser", "browser.exe", "Rivers");
        browser.windows.extend(["Clouds".to_owned(), "Mail".to_owned()]);
        list.answered(pc(1), Ok(vec![browser]));
        let rows = list.rows(false);
        assert_eq!(rows[0].note, "Rivers, and 2 more windows");
        assert_eq!(rows[0].amount, "96 MB");
        list.answered(pc(1), Err("nobody is signed in on this PC".into()));
        assert!(list.rows(true).is_empty());
        let note = "It didn't work for Amira: nobody is signed in on this PC";
        assert_eq!(list.note(), (note.into(), true));
    }

    #[test]
    fn a_program_that_asks_can_be_closed_without_asking() {
        let asked = [(1, "Amira"), (2, "Ben"), (3, "Chloé")];
        let mut list = ProgramList::new(asked.map(|(n, name)| (pc(n), name.to_owned())).to_vec());
        let writer = || Ok(vec![program("Writer", "writer.exe", "Essay")]);
        (1..=3).for_each(|n| list.answered(pc(n), writer()));
        list.closed("writer.exe", vec![(pc(1), Ok(0)), (pc(2), Ok(1)), (pc(3), Ok(2))]);
        let asks = "Writer is still open on 2 PCs. It may be asking the students whether to save";
        assert_eq!(list.note(), (asks.into(), true));
        let rows = list.rows(false);
        assert!(rows[0].stubborn);
        assert_eq!(rows[0].note, "Ben and Chloé");
        list.closed("writer.exe", vec![(pc(2), Ok(0)), (pc(3), Ok(0))]);
        assert_eq!(list.note(), ("Closed Writer for 2 students".into(), false));
        assert!(list.rows(false).is_empty());

        // Opened again, it is asked again.
        (1..=3).for_each(|n| list.answered(pc(n), writer()));
        list.closed("writer.exe", vec![(pc(1), Ok(1))]);
        let asks = "Writer is still open. It may be asking Amira whether to save";
        assert_eq!(list.note().0, asks);
        (1..=3).for_each(|n| list.answered(pc(n), Ok(vec![])));
        (1..=3).for_each(|n| list.answered(pc(n), writer()));
        assert!(!list.rows(false)[0].stubborn);
        let refused = "it runs with administrator rights".to_owned();
        list.closed("writer.exe", vec![(pc(1), Ok(0)), (pc(2), Err(refused))]);
        let note = "It didn't work for Ben: it runs with administrator rights";
        assert_eq!(list.note(), (note.into(), true));
    }
}
