//! Everything a teacher can set for a PC in one go.

use serde::{Deserialize, Serialize};

use crate::{
    OutOfRange,
    apps::{AppPattern, AppPolicy, ListMode},
    limits::{DailyLimit, LimitAction},
    schedule::WeeklySchedule,
    sites::SitePolicy,
};

/// Parts of the PC that can be turned off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceRules {
    pub block_usb_storage: bool,
    pub block_optical: bool,
    pub block_printing: bool,
    pub block_task_manager: bool,
}

/// A whole number from 0 to 100.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct Percent(u8);

impl Percent {
    pub const MAX: Self = Self(100);

    pub fn new(percent: u8) -> Result<Self, OutOfRange> {
        if percent <= Self::MAX.0 {
            Ok(Self(percent))
        } else {
            Err(OutOfRange { value: percent.into(), max: Self::MAX.0.into() })
        }
    }

    pub fn get(self) -> u8 {
        self.0
    }
}

impl TryFrom<u8> for Percent {
    type Error = OutOfRange;

    fn try_from(percent: u8) -> Result<Self, OutOfRange> {
        Self::new(percent)
    }
}

impl From<Percent> for u8 {
    fn from(percent: Percent) -> Self {
        percent.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct SoundRule {
    pub muted: bool,
    /// `None` leaves the volume to the student.
    pub volume_percent: Option<Percent>,
}

/// A complete set of rules for a PC. The default one restricts nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleSet {
    pub id: u64,
    pub name: String,
    pub block_internet: bool,
    pub apps: AppPolicy,
    pub sites: SitePolicy,
    pub devices: DeviceRules,
    pub sound: Option<SoundRule>,
    pub limit: Option<DailyLimit>,
    /// When the rules apply. `None` means always.
    pub schedule: Option<WeeklySchedule>,
}
