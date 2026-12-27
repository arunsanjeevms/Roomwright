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
