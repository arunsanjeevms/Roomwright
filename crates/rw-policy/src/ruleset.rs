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

impl RuleSet {
    /// Whether these rules change nothing for a student, whatever the time.
    pub fn is_unrestricted(&self) -> bool {
        self.restrictions().is_empty()
    }

    /// Tells the student which rules apply, in short lines. There are none if
    /// nothing is restricted.
    ///
    /// Blocked websites, apps and words are never named. A list of them would
    /// only give ideas.
    pub fn summary(&self) -> Vec<String> {
        let mut lines = self.restrictions();
        if self.schedule.is_some() && !lines.is_empty() {
            lines.push("These rules are only on at certain times".to_owned());
        }
        lines
    }

    fn restrictions(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if self.block_internet {
            lines.push("The internet is turned off".to_owned());
        } else {
            lines.extend(sites_line(&self.sites));
            if self.sites.has_keywords() {
                lines.push("Pages with certain words in the title are blocked".to_owned());
            }
        }
        lines.extend(apps_line(&self.apps));
        lines.extend(device_lines(self.devices));
        lines.extend(self.sound.and_then(sound_line));
        lines.extend(self.limit.as_ref().map(limit_line));
        lines
    }
}

fn sites_line(sites: &SitePolicy) -> Option<String> {
    list_line(sites.mode, Some(sites.listed_sites()), "website")
}

fn apps_line(apps: &AppPolicy) -> Option<String> {
    let can_count = apps.patterns.iter().all(AppPattern::is_one_app);
    list_line(apps.mode, can_count.then_some(apps.patterns.len()), "app")
}

/// `count` is `None` if there are several, but nobody can say how many.
fn list_line(mode: ListMode, count: Option<usize>, thing: &str) -> Option<String> {
    let line = match (mode, count) {
        (ListMode::Open, _) | (ListMode::BlockListed, Some(0)) => return None,
        (ListMode::BlockAll, _) | (ListMode::OnlyListed, Some(0)) => {
            format!("No {thing}s are available")
        }
        (ListMode::OnlyListed, Some(1)) => format!("Only 1 {thing} is available"),
        (ListMode::OnlyListed, Some(count)) => format!("Only {count} {thing}s are available"),
        (ListMode::OnlyListed, None) => format!("Only some {thing}s are available"),
        (ListMode::BlockListed, Some(1)) => format!("1 {thing} is blocked"),
        (ListMode::BlockListed, Some(count)) => format!("{count} {thing}s are blocked"),
        (ListMode::BlockListed, None) => format!("Some {thing}s are blocked"),
    };
    Some(line)
}

fn device_lines(devices: DeviceRules) -> impl Iterator<Item = String> {
    [
        (devices.block_usb_storage, "USB drives are blocked"),
        (devices.block_optical, "CDs and DVDs are blocked"),
        (devices.block_printing, "Printing is turned off"),
        (devices.block_task_manager, "Task Manager is turned off"),
    ]
    .into_iter()
    .filter(|(is_blocked, _)| *is_blocked)
    .map(|(_, line)| line.to_owned())
}

fn sound_line(sound: SoundRule) -> Option<String> {
    match sound.volume_percent {
        _ if sound.muted => Some("Sound is turned off".to_owned()),
        Some(Percent(0)) => Some("Sound is turned off".to_owned()),
        Some(Percent(percent)) => Some(format!("The volume is set to {percent}%")),
        None => None,
    }
}

fn limit_line(limit: &DailyLimit) -> String {
    if limit.minutes == 0 {
        return "You can't use this PC today".to_owned();
    }
    let what_happens = match limit.action {
        LimitAction::SignOut => "you are signed out",
        LimitAction::Lock => "it locks",
        LimitAction::ShutDown => "it shuts down",
        LimitAction::Restart => "it restarts",
        LimitAction::Sleep | LimitAction::Hibernate => "it goes to sleep",
    };
    format!("You can use this PC for {} a day, then {what_happens}", time_in_words(limit.minutes))
}

/// Such as "45 minutes" or "1 hour 30 minutes".
fn time_in_words(minutes: u32) -> String {
    let part = |count: u32, unit: &str| match count {
        0 => None,
        1 => Some(format!("1 {unit}")),
        _ => Some(format!("{count} {unit}s")),
    };
    let parts = [part(minutes / 60, "hour"), part(minutes % 60, "minute")];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" ")
}
