//! Adds up notes in the way somebody has asked for.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ops::Range,
};

use jiff::{Timestamp, civil::Date, tz::TimeZone};
use rw_proto::{PublicKey, UsageNote, Used};

use crate::{Cell, Column, Table, Width};

/// Notes about the same thing with a shorter break than this belong together, in
/// milliseconds.
const SHORT_BREAK: i64 = 60 * 1000;

/// What a report is about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum About {
    #[default]
    Programs,
    Websites,
    /// Who was signed in, and whether they did something.
    Attendance,
    /// Everything that ran, seen or unseen.
    Processes,
}

/// What each row of a report stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum By {
    /// A program or a website.
    Thing,
    /// A page of a website.
    Page,
    Student,
    Pc,
    Day,
    /// Each time by itself.
    Each,
}

impl About {
    pub const ALL: [Self; 4] = [Self::Programs, Self::Websites, Self::Attendance, Self::Processes];

    /// How its notes can be added up. The first one is the most usual.
    pub fn ways(self) -> &'static [By] {
        match self {
            Self::Programs => &[By::Thing, By::Student, By::Pc, By::Day, By::Each],
            Self::Websites => &[By::Thing, By::Page, By::Student, By::Pc, By::Day, By::Each],
            Self::Attendance => &[By::Student, By::Pc, By::Day, By::Each],
            Self::Processes => &[By::Thing, By::Pc, By::Day, By::Each],
        }
    }
}

#[derive(Clone, Debug)]
pub struct Question {
    pub about: About,
    pub by: By,
    /// In milliseconds since 1970.
    pub time: Range<i64>,
    /// Only these PCs, or all.
    pub pcs: Option<HashSet<PublicKey>>,
    /// Each of these words has to be somewhere in what a note is about, in the name of
    /// the student or in that of the PC.
    pub words: String,
    /// Tells where one day ends and the next begins.
    pub zone: TimeZone,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Name(String),
    Pc(PublicKey),
    Day(Date),
    /// In the order in which they were seen.
    Each(usize),
}

/// What a row adds up.
#[derive(Clone, Debug, Default)]
struct Sum {
    /// What people call it.
    name: String,
    /// The file of a program, or the address of a page.
    detail: String,
    site: String,
    user: String,
    pc: Option<PublicKey>,
    /// How long it was in front, or somebody was signed in, or kept the processor busy.
    long: u64,
    active: u64,
    /// How often it was started, or somebody signed in.
    count: u64,
    memory: u64,
    first: i64,
    last: i64,
    things: BTreeSet<String>,
    students: BTreeSet<String>,
    pcs: BTreeSet<PublicKey>,
}

/// One note, whatever it is about.
struct Entry<'a> {
    name: &'a str,
    /// The same for all notes about the same thing.
    key: String,
    detail: &'a str,
    site: &'a str,
    long: u64,
    active: u64,
    count: u64,
    memory: u64,
}

pub struct Report {
    question: Question,
    words: Vec<String>,
    /// How PCs are called.
    names: HashMap<PublicKey, String>,
    sums: BTreeMap<Key, Sum>,
    /// The last row for whatever goes on, if each time counts by itself.
    going_on: HashMap<(PublicKey, String, String), usize>,
    /// Who used a PC last.
    here: HashMap<PublicKey, String>,
    has_pages: bool,
}

impl Report {
    pub fn new(question: Question, names: HashMap<PublicKey, String>) -> Self {
        let words = question.words.to_lowercase().split_whitespace().map(str::to_owned).collect();
        Self {
            question,
            words,
            names,
            sums: BTreeMap::new(),
            going_on: HashMap::new(),
            here: HashMap::new(),
            has_pages: false,
        }
    }

    /// Notes of the same PC have to come in the order of time.
    pub fn add(&mut self, pc: &PublicKey, note: &UsageNote) {
        let Some(mut entry) = self.entry(note) else { return };
        if self.question.about == About::Attendance {
            // The notes of a longer visit all count as one.
            let before = self.here.insert(*pc, note.user.clone());
            let is_new = before.as_ref() != Some(&note.user) || entry.count > 0;
            entry.count = u64::from(is_new);
        }
        let is_wanted = self.question.time.contains(&note.began)
            && self.question.pcs.as_ref().is_none_or(|pcs| pcs.contains(pc))
            && self.has_words(pc, note, &entry);
        if !is_wanted {
            return;
        }
        let key = self.key(pc, note, &entry);
        let sum = self.sums.entry(key).or_insert_with(|| Sum {
            first: note.began,
            last: note.ended,
            ..Sum::default()
        });
        entry.name.clone_into(&mut sum.name);
        entry.detail.clone_into(&mut sum.detail);
        entry.site.clone_into(&mut sum.site);
        sum.user.clone_from(&note.user);
        sum.pc = Some(*pc);
        sum.long += entry.long;
        sum.active += entry.active;
        sum.count += entry.count;
        sum.memory = sum.memory.max(entry.memory);
        sum.first = sum.first.min(note.began);
        sum.last = sum.last.max(note.ended);
        sum.things.insert(entry.key);
        sum.students.insert(note.user.clone());
        sum.pcs.insert(*pc);
    }

    /// `None` if the report is about something else.
    fn entry<'a>(&mut self, note: &'a UsageNote) -> Option<Entry<'a>> {
        let nothing = Entry {
            name: "",
            key: String::new(),
            detail: "",
            site: "",
            long: 0,
            active: 0,
            count: 0,
            memory: 0,
        };
        let entry = match (self.question.about, &note.used) {
            (About::Attendance, Used::Pc { arrived, active }) => Entry {
                long: u64::try_from(note.ended - note.began).unwrap_or(0),
                active: (*active).into(),
                count: (*arrived).into(),
                ..nothing
            },
            (About::Programs, Used::Program { name, file, front, active }) => Entry {
                name,
                key: file.to_lowercase(),
                detail: file,
                long: (*front).into(),
                active: (*active).into(),
                ..nothing
            },
            (About::Websites, Used::Site { site, page, front, active }) => {
                self.has_pages |= page.is_some();
                let (long, active) = ((*front).into(), (*active).into());
                match page {
                    Some(page) if matches!(self.question.by, By::Page | By::Each) => Entry {
                        name: if page.title.is_empty() { &page.address } else { &page.title },
                        key: page.address.clone(),
                        detail: &page.address,
                        site,
                        long,
                        active,
                        ..nothing
                    },
                    // Whatever is only known by name isn't a page.
                    None if self.question.by == By::Page => return None,
                    _ => Entry { name: site, key: site.clone(), site, long, active, ..nothing },
                }
            }
            (About::Processes, Used::Process { name, file, started, processor, memory }) => Entry {
                name,
                key: file.to_lowercase(),
                detail: file,
                long: (*processor).into(),
                count: (*started).into(),
                memory: *memory,
                ..nothing
            },
            _ => return None,
        };
        Some(entry)
    }

    fn has_words(&self, pc: &PublicKey, note: &UsageNote, entry: &Entry<'_>) -> bool {
        if self.words.is_empty() {
            return true;
        }
        let pc = self.names.get(pc).map_or("", String::as_str);
        let all = [entry.name, entry.detail, entry.site, &note.user, pc].join("\n").to_lowercase();
        self.words.iter().all(|word| all.contains(word))
    }

    fn key(&mut self, pc: &PublicKey, note: &UsageNote, entry: &Entry<'_>) -> Key {
        match self.question.by {
            By::Thing | By::Page => Key::Name(entry.key.clone()),
            By::Student => Key::Name(note.user.clone()),
            By::Pc => Key::Pc(*pc),
            By::Day => {
                let at = Timestamp::from_millisecond(note.began).unwrap_or(Timestamp::UNIX_EPOCH);
                Key::Day(at.to_zoned_datetime(self.question.zone.clone()).date())
            }
            By::Each => {
                let next = self.sums.len();
                let going_on = (*pc, note.user.clone(), entry.key.clone());
                let before = self.going_on.get(&going_on).copied();
                let goes_on = before.filter(|before| match self.question.about {
                    // A PC that was asleep for a while is still the same visit.
                    About::Attendance => entry.count == 0,
                    _ => self
                        .sums
                        .get(&Key::Each(*before))
                        .is_some_and(|sum| note.began - sum.last <= SHORT_BREAK),
                });
                let row = goes_on.unwrap_or(next);
                self.going_on.insert(going_on, row);
                Key::Each(row)
            }
        }
    }

    /// The largest rows come first. Days and single times come in their own order.
    pub fn finish(self) -> Table {
        let Self { question: Question { about, by, .. }, names, sums, has_pages, .. } = self;
        let fields = fields(about, by, has_pages);
        let measure = fields.iter().position(|(_, field)| *field == Field::Long).unwrap_or(0);
        let rows = sums
            .into_iter()
            .map(|(key, sum)| {
                fields.iter().map(|(_, field)| field.of(&key, &sum, &names)).collect()
            })
            .collect();
        let columns = fields.into_iter().map(|(column, _)| column).collect();
        let mut table = Table { columns, rows, measure };
        if !matches!(by, By::Day | By::Each) {
            table.sort_by(measure, true);
        }
        table
    }
}

/// What a column shows of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Name,
    Detail,
    Site,
    User,
    Pc,
    Day,
    Long,
    Active,
    Idle,
    Count,
    Memory,
    First,
    Last,
    Things,
    Students,
    Pcs,
}

fn fields(about: About, by: By, has_pages: bool) -> Vec<(Column, Field)> {
    let small = |title, field| (Column { title, width: Width::Small }, field);
    let moment = |title, field| (Column { title, width: Width::Medium }, field);
    let name = |title, field| (Column { title, width: Width::Name }, field);
    let wide = |title, field| (Column { title, width: Width::Wide }, field);

    let (thing, things) = match about {
        About::Websites => ("Website", "Websites"),
        _ => ("Program", "Programs"),
    };
    let long = match about {
        About::Attendance => small("Signed in", Field::Long),
        About::Processes => small("Processor time", Field::Long),
        _ => small("In front", Field::Long),
    };
    let more: &[_] = match about {
        About::Attendance => &[
            small("Active", Field::Active),
            small("Idle", Field::Idle),
            small("Sign-ins", Field::Count),
        ],
        About::Processes => &[small("Started", Field::Count), small("Most memory", Field::Memory)],
        _ => &[small("Active", Field::Active)],
    };
    let students = small("Students", Field::Students);
    let pcs = small("PCs", Field::Pcs);
    let last = moment("Last seen", Field::Last);
    let mut columns = Vec::new();
    match by {
        By::Thing => {
            columns.push(name(thing, Field::Name));
            if about != About::Websites {
                columns.push(name("File", Field::Detail));
            }
            columns.push(long);
            columns.extend(more);
            if about != About::Processes {
                columns.push(students);
            }
            columns.extend([pcs, last]);
        }
        By::Page => {
            columns.extend([wide("Page", Field::Name), wide("Address", Field::Detail)]);
            columns.push(long);
            columns.extend(more);
            columns.extend([students, pcs, last]);
        }
        By::Student | By::Pc => {
            let (first, others) = if by == By::Student {
                (name("Student", Field::User), pcs)
            } else {
                (name("PC", Field::Pc), students)
            };
            columns.extend([first, long]);
            // The memory of different programs can't be added up.
            columns.extend(more.iter().filter(|(_, field)| *field != Field::Memory));
            if about != About::Attendance {
                columns.push(small(things, Field::Things));
            }
            columns.push(others);
            if about == About::Attendance {
                columns.push(moment("First seen", Field::First));
            }
            columns.push(last);
        }
        By::Day => {
            columns.extend([moment("Day", Field::Day), long]);
            columns.extend(more.iter().filter(|(_, field)| *field != Field::Memory));
            if about != About::Attendance {
                columns.push(small(things, Field::Things));
            }
            columns.extend([students, pcs]);
        }
        By::Each => {
            columns.extend([moment("From", Field::First), moment("Until", Field::Last)]);
            columns.extend([name("PC", Field::Pc), name("Student", Field::User)]);
            match about {
                About::Attendance => {}
                About::Websites if has_pages => {
                    columns.push(name(thing, Field::Site));
                    columns.push(wide("Page", Field::Name));
                }
                _ => columns.push(name(thing, Field::Name)),
            }
            columns.push(long);
            columns.extend(
                more.iter()
                    .filter(|(_, field)| about != About::Attendance || *field != Field::Count),
            );
            if about == About::Websites && has_pages {
                columns.push(wide("Address", Field::Detail));
            }
        }
    }
    columns
}

impl Field {
    fn of(self, key: &Key, sum: &Sum, names: &HashMap<PublicKey, String>) -> Cell {
        let moment =
            |ms| Cell::Moment(Timestamp::from_millisecond(ms).unwrap_or(Timestamp::UNIX_EPOCH));
        let count = |many: usize| Cell::Count(many as u64);
        match self {
            Self::Name => Cell::Text(sum.name.clone()),
            Self::Detail => Cell::Text(sum.detail.clone()),
            Self::Site => Cell::Text(sum.site.clone()),
            Self::User => Cell::Text(sum.user.clone()),
            Self::Pc => {
                let name = sum.pc.as_ref().and_then(|pc| names.get(pc));
                Cell::Text(name.map_or_else(|| "A removed PC".to_owned(), Clone::clone))
            }
            Self::Day => match key {
                Key::Day(day) => Cell::Day(*day),
                _ => Cell::Text(String::new()),
            },
            Self::Long => Cell::Time(sum.long),
            Self::Active => Cell::Time(sum.active),
            Self::Idle => Cell::Time(sum.long.saturating_sub(sum.active)),
            Self::Count => Cell::Count(sum.count),
            Self::Memory => Cell::Memory(sum.memory),
            Self::First => moment(sum.first),
            Self::Last => moment(sum.last),
            Self::Things => count(sum.things.len()),
            Self::Students => count(sum.students.len()),
            Self::Pcs => count(sum.pcs.len()),
        }
    }
}

#[cfg(test)]
mod tests {
    use rw_proto::PageSeen;

    use super::*;

    const MINUTE: i64 = 60 * 1000;
    const STEP: i64 = 5 * MINUTE;
    const DAY: i64 = 24 * 60 * MINUTE;
    const ONE: PublicKey = PublicKey([1; 32]);
    const TWO: PublicKey = PublicKey([2; 32]);

    fn question(about: About, by: By) -> Question {
        Question {
            about,
            by,
            time: 0..7 * DAY,
            pcs: None,
            words: String::new(),
            zone: TimeZone::UTC,
        }
    }

    /// The rows in words, with bars between the cells.
    fn ask(question: Question, notes: &[(PublicKey, UsageNote)]) -> Vec<String> {
        let names = HashMap::from([(ONE, "LAB-01".to_owned()), (TWO, "LAB-02".to_owned())]);
        let mut report = Report::new(question, names);
        for (pc, note) in notes {
            report.add(pc, note);
        }
        let table = report.finish();
        assert!(table.rows.iter().all(|row| row.len() == table.columns.len()));
        let heads: Vec<_> = table.columns.iter().map(|column| column.title).collect();
        let line = |row: &Vec<Cell>| {
            row.iter().map(|cell| cell.in_words(&TimeZone::UTC)).collect::<Vec<_>>().join(" | ")
        };
        std::iter::once(heads.join(" | ")).chain(table.rows.iter().map(line)).collect()
    }

    fn note(user: &str, began: i64, long: i64, used: Used) -> UsageNote {
        UsageNote { user: user.into(), began, ended: began + long, used }
    }

    fn program(user: &str, began: i64, name: &str, minutes: u32) -> UsageNote {
        let front = minutes * MINUTE as u32;
        let file = format!("{}.exe", name.to_lowercase());
        let used = Used::Program { name: name.into(), file, front, active: front / 2 };
        note(user, began, STEP, used)
    }

    fn some_programs() -> Vec<(PublicKey, UsageNote)> {
        vec![
            (ONE, program("amira", 0, "Writer", 4)),
            (ONE, program("amira", 0, "Atlas", 1)),
            (TWO, program("ben", 0, "Writer", 5)),
            (ONE, program("amira", STEP, "Writer", 5)),
            (ONE, program("amira", DAY + 9 * STEP, "Writer", 2)),
        ]
    }

    #[test]
    fn programs_by_whatever_matters() {
        let ask = |by| ask(question(About::Programs, by), &some_programs());
        assert_eq!(
            ask(By::Thing),
            [
                "Program | File | In front | Active | Students | PCs | Last seen",
                "Writer | writer.exe | 16 min | 8 min | 2 | 2 | 2 Jan 1970, 00:50",
                "Atlas | atlas.exe | 1 min | 30 s | 1 | 1 | 1 Jan 1970, 00:05",
            ]
        );
        assert_eq!(
            ask(By::Student),
            [
                "Student | In front | Active | Programs | PCs | Last seen",
                "amira | 12 min | 6 min | 2 | 1 | 2 Jan 1970, 00:50",
                "ben | 5 min | 3 min | 1 | 1 | 1 Jan 1970, 00:05",
            ]
        );
        assert_eq!(ask(By::Pc)[1], "LAB-01 | 12 min | 6 min | 2 | 1 | 2 Jan 1970, 00:50");
        assert_eq!(
            ask(By::Day)[1..],
            [
                "Thu 1 Jan 1970 | 15 min | 8 min | 2 | 2 | 2",
                "Fri 2 Jan 1970 | 2 min | 1 min | 1 | 1 | 1"
            ]
        );
        assert_eq!(
            ask(By::Each),
            [
                "From | Until | PC | Student | Program | In front | Active",
                "1 Jan 1970, 00:00 | 1 Jan 1970, 00:10 | LAB-01 | amira | Writer | 9 min | 5 min",
                "1 Jan 1970, 00:00 | 1 Jan 1970, 00:05 | LAB-01 | amira | Atlas | 1 min | 30 s",
                "1 Jan 1970, 00:00 | 1 Jan 1970, 00:05 | LAB-02 | ben | Writer | 5 min | 3 min",
                "2 Jan 1970, 00:45 | 2 Jan 1970, 00:50 | LAB-01 | amira | Writer | 2 min | 1 min",
            ]
        );
    }

    #[test]
    fn a_question_can_be_narrowed_down() {
        let rows = |question| ask(question, &some_programs()).len() - 1;
        let all = question(About::Programs, By::Each);
        assert_eq!(rows(all.clone()), 4);
        assert_eq!(rows(Question { time: DAY..2 * DAY, ..all.clone() }), 1);
        assert_eq!(rows(Question { pcs: Some(HashSet::from([TWO])), ..all.clone() }), 1);
        for (words, found) in
            [("WRITER", 3), ("lab-01 writer", 2), ("ben atlas", 0), ("  atl ", 1), ("ben", 1)]
        {
            assert_eq!(rows(Question { words: words.into(), ..all.clone() }), found, "{words}");
        }
        assert_eq!(rows(question(About::Websites, By::Thing)), 0);
        // Where a day ends depends on the place.
        let zone = TimeZone::fixed(jiff::tz::offset(-1));
        assert_eq!(rows(Question { by: By::Day, zone, ..all }), 2);
    }

    #[test]
    fn visits_go_on_until_somebody_else_comes() {
        let pc = |user, began, arrived| {
            let used = Used::Pc { arrived, active: MINUTE as u32 };
            (ONE, note(user, began, STEP, used))
        };
        let notes = [
            pc("amira", 0, true),
            pc("amira", STEP, false),
            // The PC was asleep in between.
            pc("amira", 9 * STEP, false),
            pc("ben", 10 * STEP, true),
            pc("amira", 11 * STEP, true),
            // The same person signs in again.
            pc("amira", 12 * STEP, true),
        ];
        assert_eq!(
            ask(question(About::Attendance, By::Each), &notes),
            [
                "From | Until | PC | Student | Signed in | Active | Idle",
                "1 Jan 1970, 00:00 | 1 Jan 1970, 00:50 | LAB-01 | amira | 15 min | 3 min | 12 min",
                "1 Jan 1970, 00:50 | 1 Jan 1970, 00:55 | LAB-01 | ben | 5 min | 1 min | 4 min",
                "1 Jan 1970, 00:55 | 1 Jan 1970, 01:00 | LAB-01 | amira | 5 min | 1 min | 4 min",
                "1 Jan 1970, 01:00 | 1 Jan 1970, 01:05 | LAB-01 | amira | 5 min | 1 min | 4 min",
            ]
        );
        let by_student = ask(question(About::Attendance, By::Student), &notes);
        assert_eq!(
            by_student[..2],
            [
                "Student | Signed in | Active | Idle | Sign-ins | PCs | First seen | Last seen",
                "amira | 25 min | 5 min | 20 min | 3 | 1 | 1 Jan 1970, 00:00 | 1 Jan 1970, 01:05",
            ]
        );
        // A visit that had begun before the first day of the report is one all the same.
        let later = Question { time: STEP..DAY, ..question(About::Attendance, By::Student) };
        assert!(ask(later, &notes[..2])[1].starts_with("amira | 5 min | 1 min | 4 min | 0"));
    }

    #[test]
    fn websites_come_with_pages_if_those_were_noted() {
        let site = |site: &str, page: Option<&str>| {
            let page = page.map(|page| PageSeen {
                address: format!("https://{site}/{page}"),
                title: page.to_uppercase(),
            });
            let front = MINUTE as u32;
            (ONE, note("amira", 0, STEP, Used::Site { site: site.into(), page, front, active: 0 }))
        };
        let names = [site("atlas.example", None), site("news.example", None)];
        let head = |by, notes: &[_]| ask(question(About::Websites, by), notes)[0].clone();
        assert_eq!(
            head(By::Each, &names),
            "From | Until | PC | Student | Website | In front | Active"
        );
        assert_eq!(ask(question(About::Websites, By::Page), &names).len(), 1);
        let pages = [
            site("atlas.example", Some("a")),
            site("atlas.example", Some("b")),
            site("atlas.example", Some("a")),
            site("atlas.example", None),
        ];
        assert!(head(By::Each, &pages).contains("Website | Page | In front | Active | Address"));
        let by_page = ask(question(About::Websites, By::Page), &pages);
        assert_eq!(by_page.len(), 3);
        assert!(by_page[1].starts_with("A | https://atlas.example/a | 2 min"));
        assert!(ask(question(About::Websites, By::Thing), &pages)[1].contains("4 min"));
    }

    #[test]
    fn processes_say_what_they_cost() {
        let process = |pc, file: &str, started, seconds: u32, megabytes: u64| {
            let used = Used::Process {
                name: file.to_uppercase(),
                file: file.into(),
                started,
                processor: seconds * 1000,
                memory: megabytes << 20,
            };
            (pc, note("amira", 0, STEP, used))
        };
        let notes = [
            process(ONE, "scan.exe", 1, 90, 200),
            process(TWO, "scan.exe", 2, 30, 400),
            process(ONE, "note.exe", 0, 5, 20),
        ];
        assert_eq!(
            ask(question(About::Processes, By::Thing), &notes),
            [
                "Program | File | Processor time | Started | Most memory | PCs | Last seen",
                "SCAN.EXE | scan.exe | 2 min | 3 | 400 MB | 2 | 1 Jan 1970, 00:05",
                "NOTE.EXE | note.exe | 5 s | 0 | 20 MB | 1 | 1 Jan 1970, 00:05",
            ]
        );
        let by_pc = ask(question(About::Processes, By::Pc), &notes);
        assert_eq!(by_pc[0], "PC | Processor time | Started | Programs | Students | Last seen");
        assert!(by_pc[1].starts_with("LAB-01 | 2 min | 1 | 2 | 1"));
    }

    #[test]
    fn every_way_has_columns() {
        for about in About::ALL {
            for by in about.ways() {
                let columns = fields(about, *by, true);
                assert!(columns.iter().any(|(_, field)| *field == Field::Long), "{about:?} {by:?}");
            }
        }
    }
}
