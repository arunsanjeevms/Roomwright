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
