//! How long a student has used the PC today, and what happens when the time is
//! up.

use std::{ops::RangeInclusive, time::Duration};

use serde::{Deserialize, Serialize};

/// What happens to the PC when a student's time for the day is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LimitAction {
    SignOut,
    Lock,
    ShutDown,
    Restart,
    Sleep,
    Hibernate,
}

/// Such as "45 minutes" or "1 hour 30 minutes". Nothing for no time at all.
pub fn time_in_words(minutes: u32) -> String {
    let part = |count: u32, unit: &str| match count {
        0 => None,
        1 => Some(format!("1 {unit}")),
        _ => Some(format!("{count} {unit}s")),
    };
    let parts = [part(minutes / 60, "hour"), part(minutes % 60, "minute")];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" ")
}

/// How many seconds people can get to save their work.
pub const COUNTDOWNS: RangeInclusive<u32> = 15..=300;

/// How long each person may use the PC in a day.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyLimit {
    pub minutes: u32,
    /// How long people have to save their work once the time is up.
    pub countdown_secs: u32,
    /// Shown when five minutes are left. `None` or blank shows nothing.
    pub warning: Option<String>,
    pub action: LimitAction,
    /// Whether this also applies to people with administrator rights.
    pub include_admins: bool,
}

impl DailyLimit {
    pub fn applies_to(&self, is_admin: bool) -> bool {
        self.include_admins || !is_admin
    }

    /// `extra` is what someone was given on top for the day.
    pub fn remaining(&self, used: Duration, extra: Duration) -> Duration {
        self.allowed(extra).saturating_sub(used)
    }

    /// How much more to give somebody, so that they have at least this much from now
    /// on. It takes more if their time was up already.
    pub fn top_up(&self, used: Duration, extra: Duration, more: Duration) -> Duration {
        extra + used.saturating_sub(self.allowed(extra)) + more
    }

    fn allowed(&self, extra: Duration) -> Duration {
        Duration::from_secs(u64::from(self.minutes) * 60) + extra
    }

    fn has_warning(&self) -> bool {
        self.warning.as_ref().is_some_and(|text| !text.trim().is_empty())
    }
}

/// The longest time between two samples that still counts. More than this means
/// the PC was asleep or the program wasn't running.
const MAX_GAP_MS: u64 = 60_000;

/// How long passed between two samples, or `None` if they don't belong together.
fn time_between(from_ms: u64, to_ms: u64) -> Option<u64> {
    to_ms.checked_sub(from_ms).filter(|&ms| ms <= MAX_GAP_MS)
}

/// How many dates [`UsageClock`] remembers.
const KEPT_DATES: usize = 8;

/// Counts how long one person has actively used the PC on each date. Keep one
/// for each user, and save it now and then so that a restart doesn't lose time.
///
/// # When the date is changed
///
/// - Moving forward to a date for the first time starts it at zero. This can't be
///   told apart from an ordinary midnight.
/// - Moving back never gives time back. The count shown is the highest among that
///   date and the later ones already started, and time goes on counting for all of
///   them. Jumping back and forth between dates therefore resets nothing.
/// - Starting a date forgets the later ones. They came from a clock that was
///   wrong, and must not use up a student's time when they really arrive.
///
/// So whoever sets the clock forward only borrows from the date they go to: what
/// they use there is already gone when it comes. Someone who may change the clock
/// could still go to one unused date after another, but Windows reserves that for
/// administrators.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageClock {
    today: Option<i32>,
    /// Always in order of date.
    dates: Vec<DateCount>,
    /// Not saved, because the milliseconds start again after a restart.
    #[serde(skip)]
    last: Option<Sample>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct DateCount {
    date: i32,
    active_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sample {
    now_ms: u64,
    is_active: bool,
}

impl UsageClock {
    /// Takes note of what the student is doing. Call this every few seconds, and
    /// also when the PC is locked or about to sleep.
    ///
    /// - `day` numbers the calendar days, for example from 1 January 1970.
    /// - `now_ms` comes from a clock that only runs forward, such as the time
    ///   since Windows started.
    /// - `is_active` holds until the next sample, unless that comes more than 60
    ///   seconds later. Then none of the time between counts.
    pub fn record(&mut self, day: i32, now_ms: u64, is_active: bool) {
        let last = self.last.replace(Sample { now_ms, is_active });
        let active = last.filter(|sample| sample.is_active);
        // Time that crosses midnight belongs to the date it began on.
        self.count(active.and_then(|sample| time_between(sample.now_ms, now_ms)).unwrap_or(0));

        let is_ahead = self.today.replace(day).is_none_or(|today| today < day);
        if is_ahead && self.dates.iter().all(|count| count.date != day) {
            self.start(day);
        }
    }

    /// How long the PC has been used today.
    pub fn used(&self) -> Duration {
        let counts = self.dates.iter().filter(|count| Some(count.date) >= self.today);
        Duration::from_millis(counts.map(|count| count.active_ms).max().unwrap_or(0))
    }

    /// What the latest sample said.
    pub fn is_active(&self) -> bool {
        self.last.is_some_and(|sample| sample.is_active)
    }

    fn count(&mut self, ms: u64) {
        for count in self.dates.iter_mut().filter(|count| Some(count.date) >= self.today) {
            count.active_ms = count.active_ms.saturating_add(ms);
        }
    }

    fn start(&mut self, date: i32) {
        self.dates.retain(|count| count.date < date);
        self.dates.push(DateCount { date, active_ms: 0 });
        if self.dates.len() > KEPT_DATES {
            // The next date takes over the count, or going back this far would
            // give time back.
            let oldest = self.dates.remove(0);
            self.dates[0].active_ms = self.dates[0].active_ms.max(oldest.active_ms);
        }
    }
}

/// What to do right now about a daily limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LimitStep {
    /// Nothing.
    Fine { remaining: Duration },
    /// Show the limit's warning.
    Warn,
    /// Show how long is left to save work. It stays at zero after the action, for
    /// as long as the student is still there.
    Countdown { seconds_left: u32 },
    /// Do this now. It isn't asked for a second time unless the student comes back
    /// later.
    ActNow(LimitAction),
}

/// How much time is left when the warning is shown.
pub const WARNING_LEAD: Duration = Duration::from_secs(5 * 60);

/// The most time people get who come back after their time was up.
const RETURN_COUNTDOWN_MS: u64 = 30_000;

/// Turns a limit and the time used into what to do now, one step after another.
///
/// Save it together with the [`UsageClock`]. Otherwise everyone who signs in again
/// after their time was up gets another full countdown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitTimer {
    phase: Phase,
    /// How much time was left when the warning was last shown.
    warned_at: Option<Duration>,
    #[serde(skip)]
    last_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Phase {
    #[default]
    InTime,
    CountingDown {
        left_ms: u64,
    },
    Acted {
        /// Whether the student has left the PC since.
        away: bool,
    },
}

impl LimitTimer {
    /// Call this after each [`UsageClock::record`], with the same `now_ms`. `extra` is
    /// what this person was given on top for today.
    ///
    /// Once started, the countdown runs on even if the student stops doing
    /// anything. Only sleep and other gaps in the samples pause it.
    pub fn step(
        &mut self,
        limit: &DailyLimit,
        extra: Duration,
        clock: &UsageClock,
        now_ms: u64,
    ) -> LimitStep {
        let elapsed = self.last_ms.replace(now_ms).and_then(|last| time_between(last, now_ms));
        let remaining = limit.remaining(clock.used(), extra);
        if remaining.is_zero() {
            self.step_without_time(limit, clock.is_active(), elapsed)
        } else {
            self.phase = Phase::InTime;
            self.step_in_time(limit, remaining)
        }
    }

    fn step_in_time(&mut self, limit: &DailyLimit, remaining: Duration) -> LimitStep {
        // More time than before means a new day or a kinder limit, so the
        // warning is due once more.
        let has_warned = self.warned_at.is_some_and(|at| remaining <= at);
        if has_warned || remaining > WARNING_LEAD || !limit.has_warning() {
            return LimitStep::Fine { remaining };
        }
        self.warned_at = Some(remaining);
        LimitStep::Warn
    }

    fn step_without_time(
        &mut self,
        limit: &DailyLimit,
        is_active: bool,
        elapsed: Option<u64>,
    ) -> LimitStep {
        let countdown_ms = u64::from(limit.countdown_secs) * 1000;
        let left_ms = match self.phase {
            Phase::InTime => countdown_ms,
            Phase::CountingDown { left_ms } => left_ms.saturating_sub(elapsed.unwrap_or(0)),
            Phase::Acted { away } => {
                let was_away = away || elapsed.is_none();
                if !(was_away && is_active) {
                    self.phase = Phase::Acted { away: was_away || !is_active };
                    return LimitStep::Countdown { seconds_left: 0 };
                }
                countdown_ms.min(RETURN_COUNTDOWN_MS)
            }
        };
        if left_ms == 0 {
            self.phase = Phase::Acted { away: false };
            return LimitStep::ActNow(limit.action);
        }
        self.phase = Phase::CountingDown { left_ms };
        let seconds_left = u32::try_from(left_ms.div_ceil(1000)).unwrap_or(u32::MAX);
        LimitStep::Countdown { seconds_left }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const MONDAY: i32 = 20_000;
    const NO_EXTRA: Duration = Duration::ZERO;

    /// A student at a PC, sampled every ten seconds.
    #[derive(Default)]
    struct Student {
        clock: UsageClock,
        timer: LimitTimer,
        now_ms: u64,
    }

    impl Student {
        fn new() -> Self {
            let mut student = Self::default();
            student.clock.record(MONDAY, 0, true);
            student
        }

        /// Uses the PC on `day` and returns how many minutes it shows then.
        fn use_pc(&mut self, day: i32, minutes: u64) -> u64 {
            self.clock.record(day, self.now_ms, true);
            for _ in 0..minutes * 6 {
                self.now_ms += 10_000;
                self.clock.record(day, self.now_ms, true);
            }
            self.used()
        }

        fn used(&self) -> u64 {
            let used = self.clock.used();
            assert_eq!(used.as_millis() % 60_000, 0, "not a whole number of minutes");
            used.as_secs() / 60
        }

        /// One sample and one step, `secs` after the latest one.
        fn step(&mut self, limit: &DailyLimit, secs: u64, is_active: bool) -> LimitStep {
            self.now_ms += secs * 1000;
            self.clock.record(MONDAY, self.now_ms, is_active);
            self.timer.step(limit, NO_EXTRA, &self.clock, self.now_ms)
        }

        /// Saves everything and loads it again, as when the PC restarts.
        fn restart(&mut self) {
            let saved = postcard::to_stdvec(&(&self.clock, &self.timer)).unwrap();
            (self.clock, self.timer) = postcard::from_bytes(&saved).unwrap();
            self.now_ms = 0;
        }
    }

    fn limit(minutes: u32, countdown_secs: u32) -> DailyLimit {
        DailyLimit {
            minutes,
            countdown_secs,
            warning: Some("Save your work".to_owned()),
            action: LimitAction::Lock,
            include_admins: false,
        }
    }

    fn countdown(seconds_left: u32) -> LimitStep {
        LimitStep::Countdown { seconds_left }
    }

    const ACT: LimitStep = LimitStep::ActNow(LimitAction::Lock);

    #[test]
    fn only_active_time_counts() {
        let mut clock = UsageClock::default();
        for (now_ms, is_active) in
            [(0, true), (10_000, true), (20_000, false), (50_000, true), (55_000, false)]
        {
            clock.record(MONDAY, now_ms, is_active);
        }
        assert_eq!(clock.used(), Duration::from_secs(25));
        assert!(!clock.is_active());
    }

    #[test]
    fn a_gap_over_a_minute_counts_as_inactive() {
        let mut clock = UsageClock::default();
        clock.record(MONDAY, 0, true);
        clock.record(MONDAY, 60_000, true);
        assert_eq!(clock.used(), Duration::from_secs(60));
        clock.record(MONDAY, 120_001, true);
        assert_eq!(clock.used(), Duration::from_secs(60));
        clock.record(MONDAY, 9_000_000, true);
        assert_eq!(clock.used(), Duration::from_secs(60));
    }

    #[test]
    fn milliseconds_that_start_again_count_nothing() {
        let mut clock = UsageClock::default();
        clock.record(MONDAY, 50_000, true);
        clock.record(MONDAY, 1_000, true);
        assert_eq!(clock.used(), Duration::ZERO);
        clock.record(MONDAY, 3_000, true);
        assert_eq!(clock.used(), Duration::from_secs(2));
    }

    #[test]
    fn the_count_survives_a_restart() {
        let mut student = Student::new();
        student.use_pc(MONDAY, 30);
        student.restart();
        assert_eq!(student.used(), 30);
        assert!(!student.clock.is_active());
        assert_eq!(student.use_pc(MONDAY, 5), 35);
        student.restart();
        assert_eq!(student.use_pc(MONDAY + 1, 5), 5);
    }

    #[test]
    fn each_date_starts_at_zero() {
        let mut student = Student::new();
        assert_eq!(student.use_pc(MONDAY, 30), 30);
        assert_eq!(student.use_pc(MONDAY + 1, 0), 0);
        assert_eq!(student.use_pc(MONDAY + 1, 10), 10);
        // After a weekend, and across a month of holidays.
        assert_eq!(student.use_pc(MONDAY + 4, 1), 1);
        assert_eq!(student.use_pc(MONDAY + 34, 2), 2);
    }

    #[test]
    fn time_across_midnight_belongs_to_the_old_date() {
        let mut clock = UsageClock::default();
        clock.record(MONDAY, 0, true);
        clock.record(MONDAY + 1, 40_000, true);
        assert_eq!(clock.used(), Duration::ZERO);
        clock.record(MONDAY, 40_000, true);
        assert_eq!(clock.used(), Duration::from_secs(40));
    }

    #[test]
    fn setting_the_date_back_gives_no_time_back() {
        let mut student = Student::new();
        student.use_pc(MONDAY, 10);
        student.use_pc(MONDAY + 1, 50);
        // To a date with a lot of time left, and to one never used.
        assert_eq!(student.use_pc(MONDAY, 0), 50);
        assert_eq!(student.use_pc(MONDAY - 300, 0), 50);
        // Time goes on counting there, and is still counted on the real date.
        assert_eq!(student.use_pc(MONDAY - 300, 5), 55);
        assert_eq!(student.use_pc(MONDAY + 1, 0), 55);
    }

    #[test]
    fn jumping_between_dates_resets_nothing() {
        let mut student = Student::new();
        student.use_pc(MONDAY, 60);
        // The time taken from tomorrow is gone when tomorrow comes.
        assert_eq!(student.use_pc(MONDAY + 1, 60), 60);
        for _ in 0..3 {
            assert_eq!(student.use_pc(MONDAY, 0), 60);
            assert_eq!(student.use_pc(MONDAY + 1, 0), 60);
        }
        assert_eq!(student.use_pc(MONDAY + 2, 0), 0);
    }

    #[test]
    fn a_clock_that_was_wrong_locks_nobody_out_later() {
        let mut student = Student::new();
        student.use_pc(MONDAY, 5);
        // Next year for a while, then corrected.
        student.use_pc(MONDAY + 365, 40);
        assert_eq!(student.use_pc(MONDAY, 0), 40);
        for day in 1..5 {
            assert_eq!(student.use_pc(MONDAY + day, 1), 1);
        }
    }

    #[test]
    fn a_clock_that_starts_in_the_past_is_corrected_without_loss() {
        let mut student = Student::new();
        student.use_pc(MONDAY, 20);
        student.restart();
        assert_eq!(student.use_pc(0, 3), 23);
        assert_eq!(student.use_pc(MONDAY, 4), 27);
    }

    #[test]
    fn old_dates_are_forgotten_without_giving_time_back() {
        let mut student = Student::new();
        student.use_pc(MONDAY, 60);
        for day in 1..100 {
            assert_eq!(student.use_pc(MONDAY + day, 0), 0);
        }
        assert_eq!(student.clock.dates.len(), KEPT_DATES);
        assert_eq!(student.use_pc(MONDAY, 0), 60);
    }

    #[test]
    fn administrators_are_left_out_unless_asked() {
        let mut limit = limit(10, 0);
        assert!(limit.applies_to(false) && !limit.applies_to(true));
        limit.include_admins = true;
        assert!(limit.applies_to(false) && limit.applies_to(true));
    }

    #[test]
    fn a_day_from_start_to_finish() {
        let limit = limit(6, 20);
        let mut student = Student::new();
        let steps: Vec<_> = (0..40).map(|_| student.step(&limit, 10, true)).collect();

        let fine = |secs| LimitStep::Fine { remaining: Duration::from_secs(secs) };
        assert_eq!(
            steps[..7],
            [fine(350), fine(340), fine(330), fine(320), fine(310), LimitStep::Warn, fine(290)]
        );
        assert_eq!(
            steps[34..40],
            [fine(10), countdown(20), countdown(10), ACT, countdown(0), countdown(0)]
        );
        assert_eq!(steps.iter().filter(|step| **step == LimitStep::Warn).count(), 1);
    }

    #[test]
    fn a_missing_or_blank_warning_is_not_shown() {
        for warning in [None, Some("  ".to_owned())] {
            let limit = DailyLimit { warning, ..limit(1, 20) };
            let step = Student::new().step(&limit, 10, true);
            assert_eq!(step, LimitStep::Fine { remaining: Duration::from_secs(50) });
        }
    }

    #[test]
    fn a_countdown_of_zero_acts_at_once() {
        let mut student = Student::new();
        assert_eq!(student.step(&limit(0, 0), 1, true), ACT);
        assert_eq!(student.step(&limit(0, 0), 1, true), countdown(0));
    }

    #[test]
    fn the_countdown_rounds_up_and_ignores_idling() {
        let limit = limit(0, 3);
        let mut student = Student::new();
        assert_eq!(student.timer.step(&limit, NO_EXTRA, &student.clock, 0), countdown(3));
        assert_eq!(student.timer.step(&limit, NO_EXTRA, &student.clock, 1), countdown(3));
        assert_eq!(student.timer.step(&limit, NO_EXTRA, &student.clock, 2_999), countdown(1));
        assert_eq!(student.step(&limit, 3, false), ACT);
    }

    #[test]
    fn sleeping_only_pauses_the_countdown() {
        let limit = limit(0, 600);
        let mut student = Student::new();
        student.step(&limit, 0, true);
        for _ in 0..9 {
            student.step(&limit, 60, true);
        }
        assert_eq!(student.step(&limit, 30, true), countdown(30));
        assert_eq!(student.step(&limit, 3_600, true), countdown(30));
        student.restart();
        assert_eq!(student.step(&limit, 100, true), countdown(30));
        assert_eq!(student.step(&limit, 30, true), ACT);
    }

    #[test]
    fn coming_back_after_the_action_starts_a_short_countdown() {
        let limit = limit(0, 600);
        let mut student = Student::new();
        while student.step(&limit, 60, true) != ACT {}
        // Locked, then unlocked.
        assert_eq!(student.step(&limit, 10, false), countdown(0));
        assert_eq!(student.step(&limit, 10, true), countdown(30));
        assert_eq!(student.step(&limit, 30, true), ACT);
        // Signed in again.
        student.restart();
        assert_eq!(student.step(&limit, 100, true), countdown(30));
        assert_eq!(student.step(&limit, 30, true), ACT);
        // Asleep, and nobody there at first after waking up.
        assert_eq!(student.step(&limit, 100, false), countdown(0));
        assert_eq!(student.step(&limit, 10, true), countdown(30));
    }

    #[test]
    fn whoever_gets_more_time_gets_all_of_it() {
        let (limit, minutes) = (limit(10, 30), |count: u64| Duration::from_secs(count * 60));
        // In time, it comes on top of what is left.
        let extra = limit.top_up(minutes(4), NO_EXTRA, minutes(5));
        assert_eq!(limit.remaining(minutes(4), extra), minutes(11));
        // Afterwards it begins now, however long that has been.
        let late = Duration::from_secs(1234);
        let extra = limit.top_up(late, extra, minutes(5));
        assert_eq!(limit.remaining(late, extra), minutes(5));

        let mut student = Student::new();
        while student.step(&limit, 10, true) != ACT {}
        let extra = limit.top_up(student.clock.used(), NO_EXTRA, minutes(6));
        let step = student.timer.step(&limit, extra, &student.clock, student.now_ms);
        assert_eq!(step, LimitStep::Fine { remaining: minutes(6) });
    }

    #[test]
    fn more_time_starts_everything_afresh() {
        let mut student = Student::new();
        while student.step(&limit(1, 10), 10, true) != ACT {}
        assert_eq!(student.step(&limit(4, 10), 0, true), LimitStep::Warn);
        while student.step(&limit(4, 10), 10, true) != ACT {}

        student.clock.record(MONDAY + 1, student.now_ms, true);
        let step = student.timer.step(&limit(3, 10), NO_EXTRA, &student.clock, student.now_ms);
        assert_eq!(step, LimitStep::Warn);
    }

    /// What one sample says: which date it is, how long after the last, active.
    fn any_samples(days: std::ops::Range<i32>) -> impl Strategy<Value = Vec<(i32, u64, bool)>> {
        prop::collection::vec((days, 0u64..70_000, any::<bool>()), 0..60)
    }

    proptest! {
        #[test]
        fn ordinary_days_are_counted_exactly(samples in any_samples(0..2)) {
            let mut clock = UsageClock::default();
            let (mut day, mut now_ms, mut was_active, mut expected) = (0, 0, false, 0);
            for (days_later, gap_ms, is_active) in samples {
                if was_active && gap_ms <= 60_000 {
                    expected += gap_ms;
                }
                if days_later > 0 {
                    expected = 0;
                }
                (day, now_ms, was_active) = (day + days_later, now_ms + gap_ms, is_active);
                clock.record(day, now_ms, is_active);
                prop_assert_eq!(clock.used(), Duration::from_millis(expected));
            }
        }

        #[test]
        fn only_moving_forward_lowers_the_count(samples in any_samples(0..20)) {
            let mut clock = UsageClock::default();
            let (mut now_ms, mut active_ms, mut before) = (0, 0, (0, Duration::ZERO));
            for (day, gap_ms, is_active) in samples {
                now_ms += gap_ms;
                active_ms += if clock.is_active() { gap_ms } else { 0 };
                clock.record(day, now_ms, is_active);
                prop_assert!(day > before.0 || clock.used() >= before.1);
                prop_assert!(clock.used() <= Duration::from_millis(active_ms));
                before = (day, clock.used());
            }
        }

        #[test]
        fn the_action_comes_once_for_each_visit(
            gaps in prop::collection::vec(0u64..=60, 0..60),
            countdown_secs in 0u32..100,
        ) {
            let limit = limit(0, countdown_secs);
            let mut student = Student::new();
            let steps = gaps.iter().filter(|&&secs| student.step(&limit, secs, true) == ACT);
            prop_assert!(steps.count() <= 1);
        }
    }
}
