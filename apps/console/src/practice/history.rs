//! What the made-up class did in its lessons of the last two weeks, for the reports.

use jiff::{civil::Date, tz::TimeZone};
use rw_proto::{PageSeen, SiteDetail, UsageNote, UsageSettings, Used};

use super::{
    account,
    programs::{BACKUP, Facet, PAGES, effort, facet},
    screens::Random,
};
use crate::ui::Program;

/// What these PCs note.
pub const NOTED: UsageSettings =
    UsageSettings { programs: true, sites: SiteDetail::Pages, processes: true, keep_days: 30 };

const LESSONS: usize = 10;
const BEGINS_AT: i8 = 10;
const MINUTE: i64 = 60 * 1000;
/// Notes are about five minutes each, and a lesson takes ten times as long.
const STEP: i64 = 5 * MINUTE;
const STEPS: i64 = 10;

/// Pages that some have looked at as well.
const OTHER_PAGES: [(&str, &str); 5] = [
    ("museum.example/water", "Water through the ages"),
    ("words.example/estuary", "What is an estuary?"),
    ("atlas.example/lakes", "The largest lakes"),
    ("sky.example/storms", "How a storm begins"),
    ("play.example/star-hopper", "Star Hopper: tips for level 9"),
];

/// Somebody in this class.
pub struct Pupil {
    pub seat: usize,
    pub name: &'static str,
    pub usual: Program,
    /// Hardly touches the PC.
    pub is_idle: bool,
}

impl Pupil {
    /// Every note of their PC up to the day before this one, the oldest first.
    pub fn notes_until(&self, today: Date, zone: &TimeZone) -> Vec<UsageNote> {
        let mut random = Random(0x4C_41_42 + self.seat as u64);
        let mut notes = Vec::new();
        for day in school_days_before(today) {
            // Now and then somebody is ill.
            let is_there = random.next() % 17 != 0;
            let Ok(start) = zone.to_timestamp(day.at(BEGINS_AT, 0, 0, 0)) else { continue };
            if is_there {
                self.take_part(start.as_millisecond(), &mut random, &mut notes);
            }
        }
        notes
    }

    fn take_part(&self, start: i64, random: &mut Random, notes: &mut Vec<UsageNote>) {
        let mut up_to = |most: i64| i64::try_from(random.next() >> 32).unwrap_or(0) % most;
        let arrives = 20_000 + up_to(3 * MINUTE);
        let leaves = STEPS * STEP - up_to(4 * MINUTE);
        let mut started: Vec<Program> = Vec::new();
        for step in 0..STEPS {
            let began = start + (step * STEP).max(arrives);
            let ended = start + ((step + 1) * STEP).min(leaves);
            let whole = ended - began;
            let note = |used| UsageNote { user: account(self.name), began, ended, used };
            // Between half of the time and all of it.
            let busy = if self.is_idle { up_to(15) } else { 70 + up_to(31) };
            let active = |time: i64| length(time * busy / 100);
            notes.push(note(Used::Pc { arrived: step == 0, active: active(whole) }));

            let usual = if self.usual == Program::Desktop { Program::Writer } else { self.usual };
            // Most lessons begin with a text and go on with something else.
            let main = if step < 2 && usual != Program::Game { Program::Writer } else { usual };
            let share = if up_to(3) == 0 { 100 } else { 45 + up_to(50) };
            let on_main = whole * share / 100;
            let aside = match (main, up_to(9)) {
                (Program::Browser, _) => Program::Writer,
                (_, 0) => Program::Files,
                (_, 1) if step > 6 => Program::Game,
                _ => Program::Browser,
            };
            let used = [(main, on_main), (aside, whole - on_main)];
            for (program, front) in used.into_iter().filter(|(_, front)| *front > 0) {
                let Some(Facet { name, file, memory }) = facet(program) else { continue };
                let (name, file) = (name.to_owned(), file.to_owned());
                let (front, active) = (length(front), active(front));
                if program == Program::Browser {
                    let (address, title) = self.page(step, up_to(4));
                    let site = address.split('/').next().unwrap_or(address).to_owned();
                    let (address, title) = (format!("https://{address}"), title.to_owned());
                    let page = Some(PageSeen { address, title });
                    notes.push(note(Used::Site { site, page, front, active }));
                }
                let is_new = !started.contains(&program);
                if is_new {
                    started.push(program);
                }
                let processor = (f64::from(front) * effort(&file)) as u32;
                notes.push(note(Used::Program {
                    name: name.clone(),
                    file: file.clone(),
                    front,
                    active,
                }));
                let memory = memory * 1024 * (90 + up_to(25)) as u64 / 100;
                let started = is_new.into();
                notes.push(note(Used::Process { name, file, started, processor, memory }));
            }
            let (name, file) = BACKUP;
            notes.push(note(Used::Process {
                name: name.into(),
                file: file.into(),
                started: 0,
                processor: (whole as f64 * effort(file)) as u32,
                memory: 38 * 1024 * 1024,
            }));
        }
    }

    /// The page they have open, which changes every ten minutes.
    fn page(&self, step: i64, taste: i64) -> (&'static str, &'static str) {
        let at = self.seat + step as usize / 2;
        match taste {
            0 if self.usual == Program::Game => OTHER_PAGES[4],
            0 => OTHER_PAGES[at % 4],
            _ => PAGES[at % PAGES.len()],
        }
    }
}

fn length(ms: i64) -> u32 {
    u32::try_from(ms).unwrap_or(0)
}

fn school_days_before(today: Date) -> Vec<Date> {
    let days = std::iter::successors(today.yesterday().ok(), |day| day.yesterday().ok());
    let is_school_day = |day: &Date| day.weekday().to_monday_zero_offset() < 5;
    let mut days: Vec<Date> = days.filter(is_school_day).take(LESSONS).collect();
    days.reverse();
    days
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_class_has_ten_lessons_behind_it() {
        // A Tuesday.
        let today = Date::new(2026, 12, 29).unwrap();
        let days = school_days_before(today);
        assert_eq!(days.len(), LESSONS);
        assert_eq!(days[0], Date::new(2026, 12, 15).unwrap());
        assert_eq!(days[9], Date::new(2026, 12, 28).unwrap());

        let zone = TimeZone::UTC;
        for seat in 0..24 {
            let pupil =
                Pupil { seat, name: "Chloé Martin", usual: Program::Browser, is_idle: seat == 11 };
            let notes = pupil.notes_until(today, &zone);
            assert_eq!(notes, pupil.notes_until(today, &zone), "always the same");
            let visits = notes.iter().filter(|n| matches!(n.used, Used::Pc { arrived: true, .. }));
            assert!((6..=LESSONS).contains(&visits.count()));
            let end = zone.to_timestamp(today.at(0, 0, 0, 0)).unwrap().as_millisecond();
            assert!(notes.is_sorted_by_key(|note| note.began));
            for UsageNote { user, began, ended, used } in &notes {
                assert_eq!(*user, "chloe.martin");
                assert!(began < ended && *ended < end, "{began} {ended}");
                let whole = ended - began;
                match used {
                    Used::Program { front, active, .. } | Used::Site { front, active, .. } => {
                        assert!(active <= front && i64::from(*front) <= whole, "{used:?}");
                    }
                    Used::Pc { active, .. } => assert!(i64::from(*active) <= whole),
                    Used::Process { processor, .. } => assert!(i64::from(*processor) < whole),
                }
            }
        }
    }
}
