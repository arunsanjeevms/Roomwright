//! How long a student has used the PC today, and what happens when the time is
//! up.

use std::time::Duration;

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

    pub fn remaining(&self, used: Duration) -> Duration {
        Duration::from_secs(u64::from(self.minutes) * 60).saturating_sub(used)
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
