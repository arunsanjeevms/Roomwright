//! At which times of the week a set of rules applies.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::OutOfRange;

const MINUTES_PER_DAY: u32 = 24 * 60;
const MINUTES_PER_WEEK: u32 = 7 * MINUTES_PER_DAY;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Weekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Weekday {
    pub const ALL: [Self; 7] = [
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
        Self::Sunday,
    ];
}

/// A time of day in whole minutes, from 00:00 to 23:59.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub struct MinuteOfDay(u16);

impl MinuteOfDay {
    pub const MAX: Self = Self(1439);

    /// Counts from midnight, so 540 is 09:00.
    pub fn new(minute: u16) -> Result<Self, OutOfRange> {
        if minute <= Self::MAX.0 {
            Ok(Self(minute))
        } else {
            Err(OutOfRange { value: minute, max: Self::MAX.0 })
        }
    }

    pub fn get(self) -> u16 {
        self.0
    }
}

impl TryFrom<u16> for MinuteOfDay {
    type Error = OutOfRange;

    fn try_from(minute: u16) -> Result<Self, OutOfRange> {
        Self::new(minute)
    }
}

impl From<MinuteOfDay> for u16 {
    fn from(minute: MinuteOfDay) -> Self {
        minute.0
    }
}

impl fmt::Display for MinuteOfDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}:{:02}", self.0 / 60, self.0 % 60)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("type a time such as 08:30")]
pub struct BadTime;

/// Reads a time as people type it: `08:30`, `8.30`, `0830` or just `8`. `24:00` is the
/// midnight at the end of a day.
impl FromStr for MinuteOfDay {
    type Err = BadTime;

    fn from_str(text: &str) -> Result<Self, BadTime> {
        let text = text.trim();
        let (hour, minute) = match text.split_once([':', '.']) {
            Some(parts) => parts,
            None if text.len() > 2 => text.split_at_checked(text.len() - 2).ok_or(BadTime)?,
            None => (text, "00"),
        };
        let number = |text: &str, digits: std::ops::RangeInclusive<usize>| {
            let is_number = text.bytes().all(|byte| byte.is_ascii_digit());
            let number = text.parse::<u16>().ok();
            number.filter(|_| is_number && digits.contains(&text.len())).ok_or(BadTime)
        };
        match (number(hour, 1..=2)?, number(minute, 2..=2)?) {
            (24, 0) => Ok(Self(0)),
            (hour @ 0..=23, minute @ 0..=59) => Ok(Self(hour * 60 + minute)),
            _ => Err(BadTime),
        }
    }
}

/// Any of the seven days. Saved as a list of their names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "Vec<Weekday>", into = "Vec<Weekday>")]
pub struct DaySet(u8);

impl DaySet {
    pub const EVERY_DAY: Self = Self(0b111_1111);

    pub fn contains(self, day: Weekday) -> bool {
        self.0 & bit(day) != 0
    }

    pub fn insert(&mut self, day: Weekday) {
        self.0 |= bit(day);
    }

    pub fn remove(&mut self, day: Weekday) {
        self.0 &= !bit(day);
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The days in the set, starting from Monday.
    pub fn iter(self) -> impl Iterator<Item = Weekday> {
        Weekday::ALL.into_iter().filter(move |&day| self.contains(day))
    }
}

fn bit(day: Weekday) -> u8 {
    1 << day as u8
}

impl FromIterator<Weekday> for DaySet {
    fn from_iter<I: IntoIterator<Item = Weekday>>(days: I) -> Self {
        Self(days.into_iter().fold(0, |set, day| set | bit(day)))
    }
}

impl From<Vec<Weekday>> for DaySet {
    fn from(days: Vec<Weekday>) -> Self {
        days.into_iter().collect()
    }
}

impl From<DaySet> for Vec<Weekday> {
    fn from(days: DaySet) -> Self {
        days.iter().collect()
    }
}

/// A stretch of time that repeats every week on the chosen days. It includes the
/// minute it starts at, but not the one it ends at.
///
/// If `end` isn't after `start`, the window runs past midnight and belongs to the
/// day it starts on: Friday 22:00 to 06:00 ends on Saturday morning. A window
/// that starts and ends at the same time therefore lasts for 24 hours, so a whole
/// day is 00:00 to 00:00.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeeklyWindow {
    pub days: DaySet,
    pub start: MinuteOfDay,
    pub end: MinuteOfDay,
}

impl WeeklyWindow {
    fn length(&self) -> u32 {
        let (start, end) = (u32::from(self.start.0), u32::from(self.end.0));
        if end > start { end - start } else { end + MINUTES_PER_DAY - start }
    }

    /// When the window opens, in minutes since the week began.
    fn openings(&self) -> impl Iterator<Item = u32> {
        self.days.iter().map(|day| minute_of_week(day, self.start))
    }

    fn contains(&self, minute: u32) -> bool {
        self.openings().any(|opening| minutes_until(opening, minute) < self.length())
    }
}

/// Active whenever at least one of its windows is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeeklySchedule {
    pub windows: Vec<WeeklyWindow>,
}

impl WeeklySchedule {
    pub fn is_active(&self, day: Weekday, minute: MinuteOfDay) -> bool {
        self.is_active_at(minute_of_week(day, minute))
    }

    /// How long until [`is_active`](Self::is_active) gives another answer, or
    /// `None` if it never does.
    pub fn minutes_until_change(&self, day: Weekday, minute: MinuteOfDay) -> Option<u32> {
        let now = minute_of_week(day, minute);
        let is_active = self.is_active_at(now);
        // Only the edge of a window can change the answer, but not every edge
        // does, because windows may touch or overlap.
        self.windows
            .iter()
            .flat_map(|window| window.openings().flat_map(|at| [at, at + window.length()]))
            .filter(|&edge| self.is_active_at(edge) != is_active)
            .map(|edge| minutes_until(now, edge))
            .min()
    }

    fn is_active_at(&self, minute: u32) -> bool {
        self.windows.iter().any(|window| window.contains(minute))
    }
}

fn minute_of_week(day: Weekday, minute: MinuteOfDay) -> u32 {
    day as u32 * MINUTES_PER_DAY + u32::from(minute.0)
}

/// How long after `from` the week next reaches `to`. Sunday night leads to
/// Monday morning.
fn minutes_until(from: u32, to: u32) -> u32 {
    (to + MINUTES_PER_WEEK - from) % MINUTES_PER_WEEK
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{Weekday::*, *};

    fn at(hour: u16, minute: u16) -> MinuteOfDay {
        MinuteOfDay::new(hour * 60 + minute).unwrap()
    }

    fn window(
        days: impl IntoIterator<Item = Weekday>,
        start: MinuteOfDay,
        end: MinuteOfDay,
    ) -> WeeklyWindow {
        WeeklyWindow { days: days.into_iter().collect(), start, end }
    }

    fn schedule(windows: impl Into<Vec<WeeklyWindow>>) -> WeeklySchedule {
        WeeklySchedule { windows: windows.into() }
    }

    #[test]
    fn minutes_stay_within_a_day() {
        assert_eq!(MinuteOfDay::new(1439).unwrap().to_string(), "23:59");
        assert_eq!(at(9, 5).to_string(), "09:05");
        assert_eq!(MinuteOfDay::new(1440), Err(OutOfRange { value: 1440, max: 1439 }));
        assert!(MinuteOfDay::new(u16::MAX).is_err());
    }

    #[test]
    fn times_are_read_the_way_people_type_them() {
        let read = |text: &str| text.parse::<MinuteOfDay>();
        for text in ["08:30", "8:30", " 8.30 ", "0830", "830"] {
            assert_eq!(read(text), Ok(at(8, 30)), "{text:?}");
        }
        assert_eq!((read("8"), read("23:59")), (Ok(at(8, 0)), Ok(at(23, 59))));
        assert_eq!((read("24:00"), read("0")), (Ok(at(0, 0)), Ok(at(0, 0))));
        let wrong = ["", "24:01", "25", "8:60", "8:5", "8:300", "+8:30", "8:+3", "half past", "é8"];
        for text in wrong.iter().chain(&["12345", ":30", "8:", "-1", "8:30:00"]) {
            assert_eq!(read(text), Err(BadTime), "{text:?}");
        }
    }

    #[test]
    fn day_sets_add_and_remove_days() {
        let mut days: DaySet = [Friday, Monday, Friday].into_iter().collect();
        assert_eq!(days.iter().collect::<Vec<_>>(), [Monday, Friday]);
        days.insert(Sunday);
        days.remove(Monday);
        days.remove(Tuesday);
        assert_eq!(days.iter().collect::<Vec<_>>(), [Friday, Sunday]);
        assert!(DaySet::default().is_empty() && !days.is_empty());
        assert_eq!(Weekday::ALL.into_iter().collect::<DaySet>(), DaySet::EVERY_DAY);
    }

    #[test]
    fn a_window_includes_its_start_but_not_its_end() {
        let lesson = schedule([window([Monday, Wednesday], at(9, 0), at(10, 0))]);
        assert!(!lesson.is_active(Monday, at(8, 59)));
        assert!(lesson.is_active(Monday, at(9, 0)));
        assert!(lesson.is_active(Wednesday, at(9, 59)));
        assert!(!lesson.is_active(Monday, at(10, 0)));
        assert!(!lesson.is_active(Tuesday, at(9, 30)));
    }

    #[test]
    fn a_window_past_midnight_belongs_to_the_day_it_starts_on() {
        let night = schedule([window([Friday], at(22, 0), at(6, 0))]);
        assert!(!night.is_active(Friday, at(5, 0)));
        assert!(night.is_active(Friday, at(22, 0)));
        assert!(night.is_active(Saturday, at(0, 0)) && night.is_active(Saturday, at(5, 59)));
        assert!(!night.is_active(Saturday, at(6, 0)) && !night.is_active(Saturday, at(22, 0)));
    }

    #[test]
    fn sunday_night_runs_into_monday_morning() {
        let night = schedule([window([Sunday], at(23, 0), at(1, 0))]);
        assert!(night.is_active(Sunday, at(23, 30)) && night.is_active(Monday, at(0, 59)));
        assert!(!night.is_active(Monday, at(1, 0)));
        assert_eq!(night.minutes_until_change(Sunday, at(23, 30)), Some(90));
        assert_eq!(night.minutes_until_change(Monday, at(1, 0)), Some(6 * 1440 + 22 * 60));
    }

    #[test]
    fn equal_start_and_end_last_a_whole_day() {
        let whole_day = schedule([window([Tuesday], at(0, 0), at(0, 0))]);
        assert!(whole_day.is_active(Tuesday, at(0, 0)));
        assert!(whole_day.is_active(Tuesday, MinuteOfDay::MAX));
        assert!(!whole_day.is_active(Monday, MinuteOfDay::MAX));
        assert!(!whole_day.is_active(Wednesday, at(0, 0)));

        let from_noon = schedule([window([Tuesday], at(12, 0), at(12, 0))]);
        assert!(!from_noon.is_active(Tuesday, at(11, 59)));
        assert!(from_noon.is_active(Wednesday, at(11, 59)));
        assert!(!from_noon.is_active(Wednesday, at(12, 0)));
    }

    #[test]
    fn a_schedule_without_days_never_starts() {
        for never in [schedule([]), schedule([window([], at(9, 0), at(10, 0))])] {
            assert!(!never.is_active(Monday, at(9, 30)));
            assert_eq!(never.minutes_until_change(Monday, at(9, 30)), None);
        }
    }

    #[test]
    fn a_schedule_that_covers_the_week_never_changes() {
        let always = schedule([window(Weekday::ALL, at(7, 0), at(7, 0))]);
        assert!(always.is_active(Sunday, at(3, 0)));
        assert_eq!(always.minutes_until_change(Sunday, at(3, 0)), None);
    }

    #[test]
    fn the_next_change_skips_windows_that_touch_or_overlap() {
        let lessons = schedule([
            window([Monday], at(9, 0), at(10, 0)),
            window([Monday], at(10, 0), at(11, 0)),
            window([Monday], at(10, 30), at(12, 0)),
        ]);
        assert_eq!(lessons.minutes_until_change(Monday, at(8, 0)), Some(60));
        assert_eq!(lessons.minutes_until_change(Monday, at(9, 0)), Some(180));
        assert_eq!(lessons.minutes_until_change(Monday, at(12, 0)), Some(7 * 1440 - 180));
    }

    fn any_minute() -> impl Strategy<Value = MinuteOfDay> {
        // Favours a few times, so that windows often touch.
        prop_oneof![0..1440u16, prop::sample::select(vec![0u16, 540, 541, 1439])]
            .prop_map(|minute| MinuteOfDay::new(minute).unwrap())
    }

    fn any_window() -> impl Strategy<Value = WeeklyWindow> {
        (0u8..128, any_minute(), any_minute()).prop_map(|(days, start, end)| WeeklyWindow {
            days: DaySet(days),
            start,
            end,
        })
    }

    /// The day and time that follow, `minutes` later.
    fn later(day: Weekday, minute: MinuteOfDay, minutes: u32) -> (Weekday, MinuteOfDay) {
        let total = (minute_of_week(day, minute) + minutes) % MINUTES_PER_WEEK;
        let minute = MinuteOfDay::new((total % MINUTES_PER_DAY) as u16).unwrap();
        (Weekday::ALL[(total / MINUTES_PER_DAY) as usize], minute)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn every_time_is_read_back(minute in 0u16..1440, text in any::<String>()) {
            let time = MinuteOfDay::new(minute).unwrap();
            prop_assert_eq!(time.to_string().parse(), Ok(time));
            let _ = text.parse::<MinuteOfDay>();
        }

        #[test]
        fn the_next_change_agrees_with_stepping_minute_by_minute(
            windows in prop::collection::vec(any_window(), 0..4),
            day in prop::sample::select(Weekday::ALL.to_vec()),
            minute in any_minute(),
        ) {
            let schedule = schedule(windows);
            let is_active = schedule.is_active(day, minute);
            let stepped = (1..=MINUTES_PER_WEEK).find(|&minutes| {
                let (day, minute) = later(day, minute, minutes);
                schedule.is_active(day, minute) != is_active
            });
            prop_assert_eq!(schedule.minutes_until_change(day, minute), stepped);
        }

        /// Checks one window against the rule in words, without week arithmetic.
        #[test]
        fn a_window_covers_what_its_description_says(
            window in any_window(),
            today in 0usize..7,
            minute in any_minute(),
        ) {
            let on = |day: usize| window.days.contains(Weekday::ALL[day % 7]);
            let expected = if window.start < window.end {
                on(today) && window.start <= minute && minute < window.end
            } else {
                (on(today) && minute >= window.start) || (on(today + 6) && minute < window.end)
            };
            prop_assert_eq!(schedule([window]).is_active(Weekday::ALL[today], minute), expected);
        }
    }
}
