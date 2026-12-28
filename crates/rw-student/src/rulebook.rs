//! What the rules of this PC mean at a given moment. It only knows what it is
//! told: the time, who is signed in, and whether they are doing something.

use std::{collections::BTreeMap, time::Duration};

use jiff::{Timestamp, tz::TimeZone};
use rw_policy::{
    limits::{DailyLimit, LimitStep, LimitTimer, UsageClock},
    schedule::{MinuteOfDay, Weekday},
};
use rw_proto::{Rules, RulesInPlace, UsualRules};
use serde::{Deserialize, Serialize};

/// How many days the time of somebody is kept who doesn't come back.
const KEPT_DAYS: i32 = 14;
const SECONDS_PER_DAY: i64 = 24 * 60 * 60;
/// While somebody's time is counted. A minute at a time would do for counting, but
/// people should also hear in time that it is running out.
const NOW_AND_THEN: Duration = Duration::from_secs(5);
const EVERY_SECOND: Duration = Duration::from_secs(1);
/// From here on it goes by the second.
const NEARLY_OVER: Duration = Duration::from_secs(5 * 60 + 10);

/// Rules that someone has put in place here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Kept {
    pub(crate) from: String,
    pub(crate) paused: bool,
    pub(crate) rules: Rules,
}

/// Everything about the rules that has to survive a restart.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct RuleBook {
    current: Option<Kept>,
    /// What applies again after rules that were only meant for a while.
    usual: Option<Kept>,
    people: BTreeMap<String, Person>,
    /// Whose time is being counted.
    #[serde(skip)]
    counted: Option<String>,
}

/// How long someone has used this PC.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Person {
    /// The last day they were here.
    day: i32,
    /// What a teacher has given them on top for this day.
    extra: Duration,
    clock: UsageClock,
    timer: LimitTimer,
}

/// Who is at the PC, and when.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moment<'a> {
    pub(crate) now: Timestamp,
    /// From a clock that only runs forward.
    pub(crate) ms: u64,
    pub(crate) user: Option<&'a str>,
    pub(crate) is_admin: bool,
    pub(crate) is_active: bool,
}

/// What the book says about a moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reading {
    /// Whether there are rules that apply right now.
    pub(crate) on: bool,
    /// Rules that have just come to their end by themselves.
    pub(crate) ended: Option<Kept>,
    pub(crate) left: Option<Left>,
}

/// How much of their time the signed-in user has left today.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Left {
    pub(crate) remaining: Duration,
    pub(crate) step: LimitStep,
}

impl Left {
    pub(crate) fn minutes(self) -> u32 {
        whole_minutes(self.remaining)
    }
}

impl RuleBook {
    pub(crate) fn current(&self) -> Option<&Kept> {
        self.current.as_ref()
    }

    /// Puts rules in place. Lasting ones make those before them forgotten, but the
    /// ones for a while only cover them up.
    pub(crate) fn put(&mut self, from: String, rules: Rules) {
        let before = self.current.take();
        if rules.until.is_none() {
            self.usual = None;
        } else if before.as_ref().is_some_and(|kept| kept.rules.until.is_none()) {
            self.usual = before;
        }
        self.current = Some(Kept { from, paused: false, rules });
    }

    /// Takes over what has been changed about rules that are in place here, now or
    /// again later. Who set them and until when stays as it was.
    pub(crate) fn update(&mut self, new: &Rules) {
        for kept in self.current.iter_mut().chain(&mut self.usual) {
            if kept.rules.version().is_same_set(&new.version()) {
                kept.rules = Rules { until: kept.rules.until, ..new.clone() };
            }
        }
    }

    /// Takes the rules away. If they were only meant for a while, the usual ones
    /// apply again.
    pub(crate) fn take_away(&mut self) -> Option<Kept> {
        std::mem::replace(&mut self.current, self.usual.take())
    }

    /// Returns whether there is anything to pause.
    pub(crate) fn pause(&mut self, paused: bool) -> bool {
        self.current.as_mut().map(|kept| kept.paused = paused).is_some()
    }

    /// Works out what applies now, and counts the time since the last look.
    pub(crate) fn read(&mut self, moment: &Moment<'_>) -> Reading {
        let now = moment.now.as_second();
        let is_over = |kept: &mut Kept| kept.rules.until.is_some_and(|until| until <= now);
        let mut ended = None;
        while let Some(kept) = self.current.take_if(is_over) {
            self.current = self.usual.take();
            ended.get_or_insert(kept);
        }
        let on = self.current.as_ref().filter(|kept| !kept.paused && kept.is_time(moment.now));
        let limit = on.and_then(|kept| {
            let limit = kept.rules.set.limit.as_ref()?;
            let day = Local::of(moment.now, &kept.rules.time_zone).day;
            limit.applies_to(moment.is_admin).then(|| (limit.clone(), day))
        });
        let on = on.is_some();
        Reading { on, ended, left: self.count(moment, limit) }
    }

    fn count(&mut self, moment: &Moment<'_>, limit: Option<(DailyLimit, i32)>) -> Option<Left> {
        let user = moment.user.filter(|_| limit.is_some());
        if self.counted.as_deref() != user {
            // Someone else's time stands still from now on.
            let before = self.counted.take().and_then(|name| self.people.get_mut(&name));
            if let Some(person) = before {
                person.clock.record(person.day, moment.ms, false);
            }
            self.counted = user.map(str::to_owned);
        }
        let ((limit, day), user) = limit.zip(user)?;
        let is_new_day = self.people.get(user).is_none_or(|person| person.day != day);
        if is_new_day {
            self.people.retain(|_, person| person.day >= day - KEPT_DAYS);
        }
        let person = self.people.entry(user.to_owned()).or_default();
        if is_new_day {
            (person.day, person.extra) = (day, Duration::ZERO);
        }
        person.clock.record(day, moment.ms, moment.is_active);
        let remaining = limit.remaining(person.clock.used(), person.extra);
        let step = person.timer.step(&limit, person.extra, &person.clock, moment.ms);
        Some(Left { remaining, step })
    }

    /// Gives whoever is signed in this many more minutes today, counted from now if
    /// their time was up. Returns whether there is a limit at all.
    pub(crate) fn give(&mut self, minutes: u16) -> bool {
        let limit = self.current.as_ref().and_then(|kept| kept.rules.set.limit.as_ref());
        let person = self.counted.as_ref().and_then(|name| self.people.get_mut(name));
        let Some((limit, person)) = limit.zip(person) else {
            return false;
        };
        let more = Duration::from_secs(u64::from(minutes) * 60);
        person.extra = limit.top_up(person.clock.used(), person.extra, more);
        true
    }

    /// How things stand, for the consoles.
    pub(crate) fn in_place(&self, reading: &Reading) -> Option<RulesInPlace> {
        self.current.as_ref().map(|Kept { from, paused, rules }| RulesInPlace {
            version: rules.version(),
            name: rules.set.name.clone(),
            from: from.clone(),
            until: rules.until,
            then: self.usual.as_ref().map(|Kept { rules, .. }| UsualRules {
                version: rules.version(),
                name: rules.set.name.clone(),
            }),
            paused: *paused,
            on: reading.on,
            minutes_left: reading.left.map(Left::minutes),
        })
    }

    /// How long nothing changes by itself. `None` means for good.
    pub(crate) fn quiet_for(&self, now: Timestamp, reading: &Reading) -> Option<Duration> {
        if let Some(left) = reading.left {
            let is_close = left.remaining <= NEARLY_OVER;
            return Some(if is_close { EVERY_SECOND } else { NOW_AND_THEN });
        }
        let kept = self.current.as_ref()?;
        let to_the_end = kept.rules.until.map(|until| until.saturating_sub(now.as_second()));
        let is_timed = !kept.paused && kept.rules.set.schedule.is_some();
        let to_the_minute = is_timed.then(|| 60 - now.as_second().rem_euclid(60));
        let seconds = to_the_end.into_iter().chain(to_the_minute).min()?;
        Some(Duration::from_secs(seconds.max(1).unsigned_abs()))
    }
}

impl Kept {
    /// Whether these rules are meant for this time of the week.
    fn is_time(&self, now: Timestamp) -> bool {
        let Some(schedule) = &self.rules.set.schedule else {
            return true;
        };
        let here = Local::of(now, &self.rules.time_zone);
        schedule.is_active(here.weekday, here.minute)
    }
}

/// The school's time zone, or this PC's own if it doesn't know that one.
fn zone(name: &str) -> TimeZone {
    TimeZone::get(name).unwrap_or_else(|_| TimeZone::system())
}

pub(crate) fn knows_zone(name: &str) -> bool {
    TimeZone::get(name).is_ok()
}

/// The date and time at the school.
struct Local {
    /// Counted from 1 January 1970.
    day: i32,
    weekday: Weekday,
    minute: MinuteOfDay,
}

impl Local {
    fn of(now: Timestamp, time_zone: &str) -> Self {
        let here = now.to_zoned_datetime(zone(time_zone));
        let seconds = now.as_second() + i64::from(here.offset().seconds());
        let days_in = here.weekday().to_monday_zero_offset();
        let minutes = u16::from(here.hour().unsigned_abs()) * 60;
        let minute = minutes + u16::from(here.minute().unsigned_abs());
        Self {
            day: i32::try_from(seconds.div_euclid(SECONDS_PER_DAY)).unwrap_or_default(),
            weekday: Weekday::ALL[usize::from(days_in.unsigned_abs()) % 7],
            minute: MinuteOfDay::new(minute).unwrap_or(MinuteOfDay::MAX),
        }
    }
}

/// Someone with ten seconds left still has their last minute.
fn whole_minutes(time: Duration) -> u32 {
    u32::try_from(time.as_millis().div_ceil(60_000)).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use jiff::ToSpan;
    use rw_policy::{
        limits::LimitAction,
        password::HashedPassword,
        ruleset::RuleSet,
        schedule::{DaySet, WeeklySchedule, WeeklyWindow},
    };
    use rw_proto::PublicKey;
    use rw_store::SettingsFile;

    use super::*;

    /// A Monday, 08:30 in Berlin.
    const MONDAY: &str = "2027-01-11T07:30:00Z";

    /// Someone at a PC, for as long as a test wants.
    struct Pc {
        book: RuleBook,
        now: Timestamp,
        ms: u64,
        user: Option<&'static str>,
        is_admin: bool,
        is_active: bool,
    }

    impl Pc {
        fn new() -> Self {
            Self {
                book: RuleBook::default(),
                now: MONDAY.parse().unwrap(),
                ms: 0,
                user: Some("mia"),
                is_admin: false,
                is_active: true,
            }
        }

        fn read(&mut self) -> Reading {
            let Self { now, ms, user, is_admin, is_active, .. } = *self;
            self.book.read(&Moment { now, ms, user, is_admin, is_active })
        }

        /// Lets time pass, looking every ten seconds.
        fn wait(&mut self, seconds: u64) -> Reading {
            for _ in 0..seconds / 10 {
                self.now += 10.seconds();
                self.ms += 10_000;
                self.read();
            }
            self.read()
        }

        fn left(&mut self) -> Option<u32> {
            self.read().left.map(Left::minutes)
        }
    }

    fn rules(name: &str) -> Rules {
        // Every name has a number of its own.
        let id = name.bytes().fold(0, |id, byte| id * 31 % 1_000_003 + u64::from(byte));
        let set = RuleSet { id, name: name.into(), block_internet: true, ..RuleSet::default() };
        let time_zone = "Europe/Berlin".into();
        let library = PublicKey([1; 32]);
        Rules { library, edition: u32::MAX, set, time_zone, until: None, password: None }
    }

    fn limited(minutes: u32) -> Rules {
        let mut rules = rules("One hour");
        rules.set.limit = Some(DailyLimit {
            minutes,
            countdown_secs: 30,
            warning: Some("Save your work".into()),
            action: LimitAction::Lock,
            include_admins: false,
        });
        rules
    }

    #[test]
    fn rules_hold_until_they_are_paused_or_taken_away() {
        let mut pc = Pc::new();
        assert_eq!(pc.read(), Reading { on: false, ended: None, left: None });
        assert!(!pc.book.pause(true));
        let reading = pc.read();
        assert_eq!(pc.book.quiet_for(pc.now, &reading), None);

        pc.book.put("Room 12".into(), rules("Quiet"));
        let reading = pc.read();
        assert!(reading.on);
        let place = pc.book.in_place(&reading).unwrap();
        assert_eq!((place.name.as_str(), place.from.as_str()), ("Quiet", "Room 12"));
        assert!(place.on && !place.paused && place.then.is_none());

        assert!(pc.book.pause(true));
        let reading = pc.read();
        assert!(!reading.on && pc.book.in_place(&reading).unwrap().paused);
        assert!(pc.book.pause(false) && pc.read().on);

        assert_eq!(pc.book.take_away().unwrap().rules, rules("Quiet"));
        assert!(!pc.read().on && pc.book.current().is_none());
    }

    #[test]
    fn rules_for_a_while_give_way_to_the_usual_ones() {
        let mut pc = Pc::new();
        let until = |minutes: i64| Some((pc.now + minutes.minutes()).as_second());
        let exam = |minutes| Rules { until: until(minutes), ..rules("Exam") };
        let (first, second) = (exam(10), exam(20));
        pc.book.put("Room 12".into(), rules("Quiet"));
        pc.book.put("Room 12".into(), first);
        // Longer after all. That doesn't make the shorter ones usual.
        pc.book.put("Room 12".into(), second);
        let reading = pc.read();
        let then = pc.book.in_place(&reading).unwrap().then.unwrap();
        assert_eq!((then.name.as_str(), then.version), ("Quiet", rules("Quiet").version()));
        assert_eq!(pc.book.quiet_for(pc.now, &reading), Some(Duration::from_secs(20 * 60)));

        pc.now += 1199.seconds();
        assert!(pc.read().ended.is_none());
        pc.now += 1.second();
        let reading = pc.read();
        assert_eq!(reading.ended.as_ref().map(|kept| kept.rules.set.name.as_str()), Some("Exam"));
        assert_eq!(pc.book.in_place(&reading).unwrap().name, "Quiet");
        assert!(pc.read().ended.is_none(), "it only ends once");

        // Ending them early leads to the same place, and the next time to nothing.
        let shorter = Rules { until: Some(pc.now.as_second() + 60), ..rules("Exam") };
        pc.book.put("Room 12".into(), shorter);
        pc.book.take_away();
        assert_eq!(pc.book.current().unwrap().rules.set.name, "Quiet");
        pc.book.take_away();
        assert!(pc.book.current().is_none());
    }

    #[test]
    fn lasting_rules_leave_nothing_behind() {
        let mut pc = Pc::new();
        pc.book.put("Room 12".into(), rules("Quiet"));
        let short = Rules { until: Some(pc.now.as_second() + 60), ..rules("Exam") };
        pc.book.put("Room 12".into(), short);
        pc.book.put("Library".into(), rules("No games"));
        pc.book.take_away();
        assert!(pc.book.current().is_none());
    }

    #[test]
    fn changes_reach_rules_wherever_they_are_and_leave_the_rest_alone() {
        let mut pc = Pc::new();
        let exam = Rules { until: Some(pc.now.as_second() + 600), ..rules("Exam") };
        pc.book.put("Room 12".into(), limited(10));
        pc.book.put("Library".into(), exam);
        pc.book.pause(true);
        let mut longer = limited(20);
        longer.edition = 2;
        pc.book.update(&longer);
        let mut open = rules("Exam");
        (open.edition, open.set.block_internet) = (3, false);
        pc.book.update(&open);
        // The same number means nothing in the library of somebody else.
        pc.book.update(&Rules { library: PublicKey([2; 32]), edition: 4, ..limited(30) });
        pc.book.update(&rules("Quiet"));

        let kept = pc.book.current().unwrap();
        assert!(kept.paused && !kept.rules.set.block_internet);
        assert_eq!((kept.from.as_str(), kept.rules.edition), ("Library", 3));
        assert_eq!(kept.rules.until, Some(pc.now.as_second() + 600));
        pc.book.take_away();
        assert_eq!(pc.book.current().unwrap().rules, longer);
        assert_eq!(pc.left(), Some(20));
    }

    #[test]
    fn more_time_for_everyone_helps_those_whose_time_was_up() {
        let mut pc = Pc::new();
        pc.book.put("Room 12".into(), limited(5));
        pc.read();
        assert_eq!(pc.wait(340).left.unwrap().remaining, Duration::ZERO);
        pc.book.update(&limited(30));
        let left = pc.read().left.unwrap();
        assert!(matches!(left.step, LimitStep::Fine { .. }), "{left:?}");
        assert_eq!(left.minutes(), 25);
        // It works in the other direction too, with time to save something.
        pc.book.update(&limited(5));
        let step = pc.read().left.unwrap().step;
        assert!(matches!(step, LimitStep::Countdown { seconds_left: 30 }), "{step:?}");
    }

    #[test]
    fn times_are_meant_at_the_school_in_summer_and_in_winter() {
        let at = |minute| MinuteOfDay::new(minute).unwrap();
        let window = WeeklyWindow {
            days: DaySet::from_iter([Weekday::Monday]),
            start: at(8 * 60),
            end: at(10 * 60),
        };
        let mut lesson = rules("Lesson");
        lesson.set.schedule = Some(WeeklySchedule { windows: vec![window] });
        let mut pc = Pc::new();
        pc.book.put("Room 12".into(), lesson);
        for (time, expected) in [
            ("2027-01-11T06:59:59Z", false),
            ("2027-01-11T07:00:00Z", true),
            ("2027-01-11T08:59:59Z", true),
            ("2027-01-11T09:00:00Z", false),
            ("2027-01-12T07:30:00Z", false),
            // An hour earlier by the clock of the world.
            ("2027-07-12T05:59:59Z", false),
            ("2027-07-12T06:00:00Z", true),
        ] {
            pc.now = time.parse().unwrap();
            assert_eq!(pc.read().on, expected, "{time}");
        }
        // It looks again when the next minute begins.
        pc.now = "2027-01-11T06:59:48Z".parse().unwrap();
        let reading = pc.read();
        assert_eq!(pc.book.quiet_for(pc.now, &reading), Some(Duration::from_secs(12)));
        assert!(knows_zone("Asia/Kolkata") && !knows_zone("Moon/Tranquility"));
    }

    #[test]
    fn everyone_has_their_own_time_and_only_uses_it_up_while_it_counts() {
        let mut pc = Pc::new();
        pc.wait(600);
        pc.book.put("Room 12".into(), limited(60));
        assert_eq!(pc.left(), Some(60), "what was before doesn't count");
        pc.wait(600);
        assert_eq!(pc.left(), Some(50));
        pc.is_active = false;
        pc.wait(600);
        assert_eq!(pc.left(), Some(50), "nobody is there");
        pc.is_active = true;

        pc.user = Some("noah");
        assert_eq!(pc.left(), Some(60));
        pc.wait(300);
        assert_eq!(pc.left(), Some(55));
        // Administrators are left out here.
        pc.is_admin = true;
        assert_eq!(pc.wait(300).left, None);
        pc.is_admin = false;
        pc.user = None;
        assert_eq!(pc.wait(300).left, None);
        pc.user = Some("mia");
        assert_eq!(pc.left(), Some(50));

        pc.book.pause(true);
        assert_eq!(pc.wait(300).left, None);
        pc.book.pause(false);
        assert_eq!(pc.left(), Some(50));

        // Midnight in Berlin, not in London.
        pc.now = "2027-01-11T23:00:00Z".parse().unwrap();
        assert_eq!(pc.left(), Some(60));
    }

    #[test]
    fn time_runs_out_and_a_teacher_gives_more() {
        let mut pc = Pc::new();
        assert!(!pc.book.give(10), "there is no limit");
        pc.book.put("Room 12".into(), limited(10));
        pc.read();
        let reading = pc.wait(270);
        assert_eq!(pc.book.quiet_for(pc.now, &reading), Some(NOW_AND_THEN));
        let mut steps = Vec::new();
        for _ in 0..36 {
            pc.now += 10.seconds();
            pc.ms += 10_000;
            steps.push(pc.read().left.unwrap().step);
        }
        assert_eq!(steps.iter().filter(|step| **step == LimitStep::Warn).count(), 1);
        assert_eq!(steps[34], LimitStep::Countdown { seconds_left: 10 }, "{steps:?}");
        assert_eq!(steps[35], LimitStep::ActNow(LimitAction::Lock));
        let reading = pc.read();
        assert_eq!(pc.book.quiet_for(pc.now, &reading), Some(EVERY_SECOND));

        // They get all of it, although they are over their time.
        assert!(pc.book.give(10));
        assert_eq!(pc.left(), Some(10));
        pc.wait(300);
        assert!(pc.book.give(10));
        assert_eq!(pc.left(), Some(15));
        // The next day they start as usual.
        pc.now += 24.hours();
        assert_eq!(pc.left(), Some(10));
    }

    #[test]
    fn everything_is_still_there_after_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let file = SettingsFile::new(folder.path().join("rules.toml"));
        let mut pc = Pc::new();
        file.save(&pc.book).unwrap();
        assert!(file.load().unwrap().value.current().is_none());

        let mut usual = limited(30);
        usual.password = Some(HashedPassword::new("open sesame", [7; 16]).unwrap());
        pc.book.put("Room 12".into(), usual);
        let exam = Rules { until: Some(pc.now.as_second() + 9999), ..limited(20) };
        pc.book.put("Room 12".into(), exam);
        pc.read();
        pc.wait(600);
        for user in [r"SCHOOL\noah.b", "Zoë \"Z\" Ångström", "a = [b]"] {
            pc.user = Some(user);
            pc.read();
            pc.wait(60);
        }
        pc.book.give(5);
        pc.book.pause(true);
        file.save(&pc.book).unwrap();
        let before = pc.book.clone();

        pc.book = file.load().unwrap().value;
        pc.ms = 0;
        assert_eq!(pc.book.current(), before.current());
        assert_eq!(pc.book.usual, before.usual);
        pc.book.pause(false);
        for (user, left) in [("mia", 10), (r"SCHOOL\noah.b", 19), ("a = [b]", 24)] {
            pc.user = Some(user);
            assert_eq!(pc.left(), Some(left), "{user}");
        }
    }

    #[test]
    fn people_who_never_come_back_are_forgotten() {
        let mut pc = Pc::new();
        pc.book.put("Room 12".into(), limited(60));
        pc.read();
        pc.user = Some("noah");
        pc.now += 24.hours() * 14;
        pc.read();
        assert_eq!(pc.book.people.len(), 2);
        pc.now += 24.hours();
        pc.read();
        assert_eq!(pc.book.people.keys().collect::<Vec<_>>(), ["noah"]);
    }
}
