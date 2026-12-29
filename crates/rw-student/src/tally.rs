//! Adds up what somebody does on this PC, a few minutes at a time.

use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};

use jiff::Timestamp;
use rw_proto::{PageSeen, UsageNote, UsageSettings, Used};
use serde::{Deserialize, Serialize};

use crate::ProcessCost;

/// How long one note is about at most, in milliseconds. Notes begin at a full five
/// minutes, so that those of many PCs go together.
const STEP: i64 = 5 * 60 * 1000;
/// Without any news for this long, nobody knows what was going on. The PC may have been
/// asleep.
const LONGEST_LOOK: u64 = 15 * 1000;
/// Whoever was here such a short while ago hasn't signed in again. It is this service
/// that was gone.
const JUST_NOW: i64 = 2 * 60 * 1000;
/// Less processor time than this isn't worth a note.
const WORTH_NOTING: u64 = 1_000;
/// Nobody uses more different things in five minutes.
const MOST_THINGS: usize = 200;
const LONGEST_NAME: usize = 200;
const LONGEST_ADDRESS: usize = 500;

/// What the student is doing at one moment, as far as it may be noted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Glance {
    pub(crate) user: String,
    /// Whether they touch the mouse or the keyboard now and then.
    pub(crate) is_active: bool,
    /// What people call the program in front, and its file.
    pub(crate) program: Option<(String, String)>,
    pub(crate) site: Option<(String, Option<PageSeen>)>,
}

/// A moment on both clocks, in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct At {
    /// Since 1970. Somebody may set it back.
    pub(crate) clock: i64,
    /// Since some moment. This one only runs forward.
    pub(crate) ms: u64,
}

impl From<(Timestamp, u64)> for At {
    fn from((now, ms): (Timestamp, u64)) -> Self {
        Self { clock: now.as_millisecond(), ms }
    }
}

/// How long something was in front.
#[derive(Clone, Copy)]
struct Spent {
    began: i64,
    ended: i64,
    front: u32,
    active: u32,
}

/// What the copies of one program cost.
#[derive(Default)]
struct Ran {
    name: String,
    started: u32,
    processor: u64,
    memory: u64,
    /// It was there when somebody signed in, or when the notes began.
    is_listed: bool,
}

struct Period {
    user: String,
    /// Which five minutes since 1970.
    step: i64,
    arrived: bool,
    whole: Spent,
    programs: BTreeMap<(String, String), Spent>,
    sites: BTreeMap<(String, Option<(String, String)>), Spent>,
    processes: BTreeMap<String, Ran>,
}

pub(crate) struct Tally {
    what: UsageSettings,
    period: Option<Period>,
    /// What was seen last, and since when it has been added up.
    glance: Option<(Glance, u64)>,
    /// Who is signed in, as far as anybody knows.
    here: Option<String>,
    /// How much of the processor every program has had so far. `None` before the first
    /// look.
    costs: Option<HashMap<(u32, Timestamp), Duration>>,
}

impl Tally {
    /// `last` is the latest note of this PC.
    pub(crate) fn new(what: UsageSettings, last: Option<&UsageNote>, now: At) -> Self {
        let is_recent = |note: &&UsageNote| (0..JUST_NOW).contains(&(now.clock - note.ended));
        let here = last.filter(is_recent).map(|note| note.user.clone());
        Self { what, period: None, glance: None, here, costs: None }
    }

    /// Takes note of what is going on from now on. Returns what is ready to be written
    /// down.
    pub(crate) fn see(&mut self, glance: Glance, now: At) -> Vec<UsageNote> {
        self.add_up(now);
        let ready = self.turn_to(&glance.user, now);
        self.glance = Some((glance, now.ms));
        ready
    }

    /// Adds what these programs have cost since the last look.
    pub(crate) fn count(
        &mut self,
        user: &str,
        processes: Vec<ProcessCost>,
        now: At,
    ) -> Vec<UsageNote> {
        self.add_up(now);
        let ready = self.turn_to(user, now);
        let Some(period) = &mut self.period else { return ready };
        let before = self.costs.take();
        let is_first = before.is_none();
        let before = before.unwrap_or_default();
        let mut costs = HashMap::with_capacity(processes.len());
        let mut memory: BTreeMap<String, u64> = BTreeMap::new();
        for process in processes {
            let key = (process.process, process.started);
            let known = before.get(&key).copied();
            costs.insert(key, process.processor);
            // What it had cost before anybody looked says nothing about this time.
            let earlier =
                known.unwrap_or(if is_first { process.processor } else { Duration::ZERO });
            let file = short(process.file.to_lowercase(), LONGEST_NAME);
            let is_known = period.processes.contains_key(&file);
            if !is_known && period.processes.len() >= MOST_THINGS * 2 {
                continue;
            }
            *memory.entry(file.clone()).or_default() += process.memory;
            let ran = period.processes.entry(file).or_default();
            ran.name = short(process.name, LONGEST_NAME);
            ran.started += u32::from(known.is_none() && !is_first);
            ran.processor += process.processor.saturating_sub(earlier).as_millis() as u64;
            ran.is_listed |= is_first;
        }
        for (file, memory) in memory {
            if let Some(ran) = period.processes.get_mut(&file) {
                ran.memory = ran.memory.max(memory);
            }
        }
        period.whole.ended = period.whole.ended.max(now.clock);
        self.costs = Some(costs);
        ready
    }

    /// Nobody is signed in any more, or it can't be told what they are doing.
    pub(crate) fn left(&mut self, now: At) -> Vec<UsageNote> {
        let ready = self.finish(now);
        (self.here, self.glance, self.costs) = (None, None, None);
        ready
    }

    /// Hands over everything so far. It goes on from here.
    pub(crate) fn finish(&mut self, now: At) -> Vec<UsageNote> {
        self.add_up(now);
        self.period.take().map_or_else(Vec::new, |period| period.into_notes(&self.what))
    }

    /// Whether some notes have been waiting this long, in milliseconds.
    pub(crate) fn has_waited(&self, long: i64, now: At) -> bool {
        self.period.as_ref().is_some_and(|period| now.clock - period.whole.began >= long)
    }

    /// Adds the time since the last look to what was going on then.
    fn add_up(&mut self, now: At) {
        let Some((glance, since)) = &mut self.glance else { return };
        let passed = now.ms.saturating_sub(*since);
        let counted = passed.min(LONGEST_LOOK);
        let began = now.clock - passed as i64;
        let (ended, counted) = (began + counted as i64, counted as u32);
        *since = now.ms;
        let glance = glance.clone();
        // Somebody may have asked for the notes in the meantime.
        if self.period.is_none() {
            self.period = Some(Period::new(&glance.user, false, began));
        }
        let Some(period) = &mut self.period else { return };
        let active = if glance.is_active { counted } else { 0 };
        period.whole.add(ended, counted, active);
        let fresh = Spent { began, ended, front: 0, active: 0 };
        if let Some((name, file)) = glance.program {
            let key = (short(file.to_lowercase(), LONGEST_NAME), short(name, LONGEST_NAME));
            if period.programs.len() < MOST_THINGS || period.programs.contains_key(&key) {
                period.programs.entry(key).or_insert(fresh).add(ended, counted, active);
            }
        }
        if let Some((site, page)) = glance.site {
            let page = page.map(|page| {
                (short(page.address, LONGEST_ADDRESS), short(page.title, LONGEST_NAME))
            });
            let key = (short(site, LONGEST_NAME), page);
            if period.sites.len() < MOST_THINGS || period.sites.contains_key(&key) {
                period.sites.entry(key).or_insert(fresh).add(ended, counted, active);
            }
        }
    }

    /// Begins a new period if this moment or this person isn't part of the current one.
    fn turn_to(&mut self, user: &str, now: At) -> Vec<UsageNote> {
        let step = now.clock.div_euclid(STEP);
        let is_current =
            self.period.as_ref().is_some_and(|period| period.step == step && period.user == user);
        if is_current {
            return Vec::new();
        }
        let arrived = self.here.as_deref() != Some(user);
        if arrived {
            self.here = Some(user.to_owned());
            // The next look lists everything that runs for them.
            self.costs = None;
        }
        let ready = self.period.replace(Period::new(user, arrived, now.clock));
        ready.map_or_else(Vec::new, |period| period.into_notes(&self.what))
    }
}

impl Spent {
    fn add(&mut self, ended: i64, front: u32, active: u32) {
        self.ended = self.ended.max(ended);
        self.front = self.front.saturating_add(front);
        self.active = self.active.saturating_add(active);
    }
}

impl Period {
    fn new(user: &str, arrived: bool, now: i64) -> Self {
        Self {
            user: user.to_owned(),
            step: now.div_euclid(STEP),
            arrived,
            whole: Spent { began: now, ended: now, front: 0, active: 0 },
            programs: BTreeMap::new(),
            sites: BTreeMap::new(),
            processes: BTreeMap::new(),
        }
    }

    fn into_notes(self, what: &UsageSettings) -> Vec<UsageNote> {
        let Self { user, arrived, whole, programs, sites, processes, .. } = self;
        let note = |spent: Spent, used| UsageNote {
            user: user.clone(),
            began: spent.began,
            ended: spent.ended,
            used,
        };
        let is_worth_it = what.programs && (arrived || whole.front > 0);
        let pc = is_worth_it.then(|| note(whole, Used::Pc { arrived, active: whole.active }));
        let was_seen = |spent: &Spent| spent.front > 0;
        let programs = programs.into_iter().filter(|(_, spent)| was_seen(spent)).map(
            |((file, name), spent)| {
                let Spent { front, active, .. } = spent;
                note(spent, Used::Program { name, file, front, active })
            },
        );
        let sites =
            sites.into_iter().filter(|(_, spent)| was_seen(spent)).map(|((site, page), spent)| {
                let Spent { front, active, .. } = spent;
                let page = page.map(|(address, title)| PageSeen { address, title });
                note(spent, Used::Site { site, page, front, active })
            });
        let is_worth_noting =
            |ran: &Ran| ran.is_listed || ran.started > 0 || ran.processor >= WORTH_NOTING;
        let processes =
            processes.into_iter().filter(|(_, ran)| is_worth_noting(ran)).map(|(file, ran)| {
                let Ran { name, started, memory, .. } = ran;
                let processor = u32::try_from(ran.processor).unwrap_or(u32::MAX);
                note(whole, Used::Process { name, file, started, processor, memory })
            });
        let mut notes: Vec<_> = pc.into_iter().chain(programs).chain(sites).collect();
        notes.extend(processes);
        notes.sort_by_key(|note| note.began);
        notes
    }
}

/// Not more than this many letters of it.
fn short(mut text: String, most: usize) -> String {
    if let Some((end, _)) = text.char_indices().nth(most) {
        text.truncate(end);
    }
    text
}

#[cfg(test)]
mod tests {
    use rw_proto::SiteDetail;

    use super::*;

    const WHAT: UsageSettings =
        UsageSettings { programs: true, sites: SiteDetail::Pages, processes: true, keep_days: 30 };
    /// Some full five minutes.
    const START: i64 = 6_000 * STEP;

    fn at(seconds: i64) -> At {
        At { clock: START + seconds * 1000, ms: (seconds * 1000) as u64 }
    }

    fn glance(user: &str, program: &str) -> Glance {
        let program = Some((program.to_owned(), format!("{program}.EXE")));
        Glance { user: user.into(), is_active: true, program, site: None }
    }

    fn tally() -> Tally {
        Tally::new(WHAT, None, at(0))
    }

    /// Each note in a few words, with times in seconds.
    fn told(notes: &[UsageNote]) -> Vec<String> {
        let line = |note: &UsageNote| {
            let (from, to) = ((note.began - START) / 1000, (note.ended - START) / 1000);
            let used = match &note.used {
                Used::Pc { arrived, active } => {
                    format!("pc{} {}", if *arrived { "+" } else { "" }, active / 1000)
                }
                Used::Program { file, front, active, .. } => {
                    format!("{file} {} {}", front / 1000, active / 1000)
                }
                Used::Site { site, page, front, .. } => {
                    let page = page.as_ref().map_or("-", |page| page.address.as_str());
                    format!("{site} {page} {}", front / 1000)
                }
                Used::Process { file, started, processor, memory, .. } => {
                    format!("{file} x{started} {processor} {memory}")
                }
            };
            format!("{} {from}-{to}: {used}", note.user)
        };
        notes.iter().map(line).collect()
    }

    #[test]
    fn time_goes_to_whatever_was_in_front() {
        let mut tally = tally();
        assert!(tally.see(glance("amira", "writer"), at(0)).is_empty());
        assert!(tally.see(glance("amira", "writer"), at(5)).is_empty());
        assert!(tally.see(glance("amira", "atlas"), at(10)).is_empty());
        let away = Glance { is_active: false, ..glance("amira", "writer") };
        assert!(tally.see(away, at(15)).is_empty());
        let notes = tally.finish(at(20));
        assert_eq!(
            told(&notes),
            ["amira 0-20: pc+ 15", "amira 0-20: writer.exe 15 10", "amira 10-15: atlas.exe 5 5"]
        );
        // It goes on without anybody signing in again.
        assert!(tally.finish(at(20)).is_empty());
        assert_eq!(
            told(&tally.finish(at(25))),
            ["amira 20-25: pc 0", "amira 20-25: writer.exe 5 0"]
        );
    }

    #[test]
    fn a_note_is_about_five_minutes_at_most() {
        let mut tally = tally();
        let mut notes = Vec::new();
        for second in (0..=900).step_by(5) {
            notes.extend(tally.see(glance("amira", "writer"), at(second)));
        }
        let pcs = told(&notes).into_iter().filter(|line| line.contains("pc")).collect::<Vec<_>>();
        assert_eq!(pcs, ["amira 0-300: pc+ 300", "amira 300-600: pc 300", "amira 600-900: pc 300"]);
    }

    #[test]
    fn a_sleeping_pc_isn_t_used() {
        let mut tally = tally();
        tally.see(glance("amira", "writer"), at(0));
        // Two hours later the lid opens again.
        let notes = tally.see(glance("amira", "writer"), at(7200));
        assert_eq!(told(&notes), ["amira 0-15: pc+ 15", "amira 0-15: writer.exe 15 15"]);
        assert_eq!(told(&tally.finish(at(7205)))[0], "amira 7200-7205: pc 5");
    }

    #[test]
    fn everybody_gets_notes_of_their_own() {
        let mut tally = tally();
        tally.see(glance("amira", "writer"), at(0));
        let notes = tally.see(glance("ben", "writer"), at(5));
        assert_eq!(told(&notes)[0], "amira 0-5: pc+ 5");
        assert_eq!(told(&tally.left(at(10)))[0], "ben 5-10: pc+ 5");
        assert!(tally.finish(at(60)).is_empty());
        tally.see(glance("ben", "writer"), at(60));
        assert_eq!(told(&tally.finish(at(65)))[0], "ben 60-65: pc+ 5");
    }

    #[test]
    fn a_restart_of_this_service_is_no_new_arrival() {
        let used = Used::Pc { arrived: true, active: 0 };
        let last = UsageNote { user: "amira".into(), began: START, ended: START + 5_000, used };
        for (second, first) in [(60, "amira 60-65: pc 5"), (600, "amira 600-605: pc+ 5")] {
            let mut tally = Tally::new(WHAT, Some(&last), at(second));
            tally.see(glance("amira", "writer"), at(second));
            assert_eq!(told(&tally.finish(at(second + 5)))[0], first);
        }
    }

    #[test]
    fn pages_count_one_by_one() {
        let mut tally = tally();
        let on = |page: &str| {
            let page = PageSeen { address: page.into(), title: "Rivers".into() };
            Glance {
                program: None,
                site: Some(("atlas.example".into(), Some(page))),
                ..glance("amira", "")
            }
        };
        tally.see(on("https://atlas.example/a"), at(0));
        tally.see(on("https://atlas.example/b"), at(5));
        tally.see(on("https://atlas.example/a"), at(10));
        assert_eq!(
            told(&tally.finish(at(15)))[1..],
            [
                "amira 0-15: atlas.example https://atlas.example/a 10",
                "amira 5-10: atlas.example https://atlas.example/b 5"
            ]
        );
    }

    fn process(id: u32, file: &str, seconds: u64, memory: u64) -> ProcessCost {
        ProcessCost {
            process: id,
            started: Timestamp::UNIX_EPOCH,
            name: file.into(),
            file: file.into(),
            processor: Duration::from_secs(seconds),
            memory,
        }
    }

    #[test]
    fn programs_cost_what_they_take_from_now_on() {
        let mut tally = tally();
        let look = [process(1, "a.exe", 100, 5), process(2, "b.exe", 9, 7)];
        tally.count("amira", look.to_vec(), at(0));
        let look =
            [process(1, "a.exe", 103, 5), process(3, "A.exe", 1, 6), process(4, "c.exe", 0, 1)];
        tally.count("amira", look.to_vec(), at(5));
        let processes = |notes: &[UsageNote]| told(notes).split_off(1);
        assert_eq!(
            processes(&tally.finish(at(10))),
            ["amira 0-5: a.exe x1 4000 11", "amira 0-5: b.exe x0 0 7", "amira 0-5: c.exe x1 0 1"]
        );
        // Whatever does nothing isn't worth another note.
        let look = [process(1, "a.exe", 103, 5), process(4, "c.exe", 2, 9)];
        tally.count("amira", look.to_vec(), at(15));
        assert_eq!(told(&tally.finish(at(20))), ["amira 15-15: c.exe x0 2000 9"]);
    }

    #[test]
    fn nobody_can_fill_the_disk_with_long_names() {
        let mut tally = tally();
        for number in 0..MOST_THINGS + 50 {
            let name = format!("{number:4}{}", "x".repeat(1000));
            tally.see(glance("amira", &name), at(number as i64));
        }
        let notes = tally.finish(at(280));
        assert_eq!(notes.len(), MOST_THINGS + 1);
        assert!(postcard_size(&notes) < 100_000);
        assert_eq!(short("äöü".into(), 2), "äö");
    }

    fn postcard_size(notes: &[UsageNote]) -> usize {
        rw_proto::encode(&notes).unwrap().len()
    }
}
