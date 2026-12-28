//! Everything a teacher can set for a PC in one go.

use serde::{Deserialize, Serialize};

use crate::{
    OutOfRange,
    apps::{AppPattern, AppPolicy, ListMode},
    limits::{COUNTDOWNS, DailyLimit, LimitAction},
    schedule::WeeklySchedule,
    sites::{OnBlock, SitePolicy},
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

/// Choices that are missing from the screen behind Ctrl+Alt+Del. The keys
/// themselves always work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenRules {
    pub no_lock: bool,
    pub no_password_change: bool,
    pub no_sign_out: bool,
    pub no_switch_user: bool,
}

impl ScreenRules {
    pub fn is_unrestricted(&self) -> bool {
        *self == Self::default()
    }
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
    /// The loudest that it can be. `None` leaves that to the student.
    pub volume_percent: Option<Percent>,
}

impl SoundRule {
    /// How loud it may be at most, in percent. `None` if nothing holds it back.
    pub fn loudest(&self) -> Option<u8> {
        if self.muted { Some(0) } else { self.volume_percent.map(Percent::get) }
    }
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
    pub screen: ScreenRules,
    pub sound: Option<SoundRule>,
    pub limit: Option<DailyLimit>,
    /// When the rules apply. `None` means always.
    pub schedule: Option<WeeklySchedule>,
}

/// The most that a set of rules may hold, so that every PC can handle it.
const LONGEST_NAME: usize = 80;
const MOST_ENTRIES: usize = 5000;
const LONGEST_TEXT: usize = 400_000;
const MOST_TIMES: usize = 100;
const MINUTES_PER_DAY: u32 = 24 * 60;

impl RuleSet {
    /// Whether these rules are of a sensible size. Everything that a teacher types
    /// is checked before, so others come from someone who doesn't follow the rules.
    pub fn is_valid(&self) -> bool {
        let RuleSet { name, apps, sites, limit, schedule, .. } = self;
        let warning = limit.as_ref().and_then(|limit| limit.warning.as_deref()).unwrap_or_default();
        let on_block = match &sites.on_block {
            OnBlock::ShowNotice(text) | OnBlock::Redirect(text) => text,
            OnBlock::CloseTab => "",
        };
        let entries = apps.patterns.len() + sites.patterns.len() + sites.keywords.len();
        // Nothing is written out before it is clear that there isn't too much of it.
        let fits = entries <= MOST_ENTRIES && {
            let apps = apps.patterns.iter().map(|pattern| pattern.to_string().len());
            let pages = sites.patterns.iter().map(|pattern| pattern.to_string().len());
            let words = sites.keywords.iter().map(String::len);
            let lists: usize = apps.chain(pages).chain(words).sum();
            lists + warning.len() + on_block.len() <= LONGEST_TEXT
        };
        name.chars().count() <= LONGEST_NAME
            && fits
            && limit.as_ref().is_none_or(|limit| {
                limit.minutes <= MINUTES_PER_DAY && COUNTDOWNS.contains(&limit.countdown_secs)
            })
            && schedule.as_ref().is_none_or(|schedule| schedule.windows.len() <= MOST_TIMES)
    }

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
        if !self.screen.is_unrestricted() {
            lines.push("Ctrl+Alt+Del offers fewer choices".to_owned());
        }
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
    sound.loudest().map(|loudest| match loudest {
        0 => "Sound is turned off".to_owned(),
        percent => format!("The sound can't be louder than {percent}%"),
    })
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sites::SitePattern;

    fn apps(mode: ListMode, patterns: &[&str]) -> RuleSet {
        let patterns = patterns.iter().map(|text| AppPattern::parse(text).unwrap()).collect();
        RuleSet { apps: AppPolicy { mode, patterns }, ..RuleSet::default() }
    }

    fn sites(mode: ListMode, patterns: &[&str]) -> RuleSet {
        let patterns = patterns.iter().map(|text| SitePattern::parse(text).unwrap()).collect();
        let sites = SitePolicy { mode, patterns, ..SitePolicy::default() };
        RuleSet { sites, ..RuleSet::default() }
    }

    fn sound(muted: bool, percent: Option<u8>) -> RuleSet {
        let volume_percent = percent.map(|percent| Percent::new(percent).unwrap());
        RuleSet { sound: Some(SoundRule { muted, volume_percent }), ..RuleSet::default() }
    }

    fn limit(minutes: u32, action: LimitAction) -> RuleSet {
        let limit = DailyLimit {
            minutes,
            countdown_secs: 60,
            warning: None,
            action,
            include_admins: false,
        };
        RuleSet { limit: Some(limit), ..RuleSet::default() }
    }

    #[test]
    fn the_default_restricts_nothing() {
        let rules = RuleSet::default();
        assert!(rules.is_unrestricted());
        assert_eq!(rules.summary(), Vec::<String>::new());
    }

    #[test]
    fn settings_without_effect_restrict_nothing() {
        for rules in [
            sites(ListMode::Open, &["example.com"]),
            sites(ListMode::BlockListed, &[]),
            apps(ListMode::Open, &["game.exe"]),
            apps(ListMode::BlockListed, &[]),
            sound(false, None),
            RuleSet { schedule: Some(WeeklySchedule::default()), ..RuleSet::default() },
            RuleSet {
                name: "Free time".to_owned(),
                sites: SitePolicy {
                    keywords: vec![" ".to_owned()],
                    on_block: OnBlock::CloseTab,
                    ..SitePolicy::default()
                },
                ..RuleSet::default()
            },
        ] {
            assert!(rules.is_unrestricted(), "{rules:?}");
            assert!(rules.summary().is_empty(), "{rules:?}");
        }
    }

    #[test]
    fn each_rule_has_its_own_line() {
        let devices = DeviceRules {
            block_usb_storage: true,
            block_optical: true,
            block_printing: true,
            block_task_manager: true,
        };
        for (rules, expected) in [
            (
                sites(ListMode::OnlyListed, &["a.com", "b.com", "c.com"]),
                "Only 3 websites are available",
            ),
            (sites(ListMode::OnlyListed, &["a.com/x", "a.com/y"]), "Only 1 website is available"),
            (sites(ListMode::OnlyListed, &[]), "No websites are available"),
            (sites(ListMode::BlockAll, &["a.com"]), "No websites are available"),
            (sites(ListMode::BlockListed, &["a.com"]), "1 website is blocked"),
            (sites(ListMode::BlockListed, &["a.com", "b.com"]), "2 websites are blocked"),
            (apps(ListMode::OnlyListed, &["word.exe", "excel"]), "Only 2 apps are available"),
            (apps(ListMode::OnlyListed, &["word*"]), "Only some apps are available"),
            (apps(ListMode::OnlyListed, &[]), "No apps are available"),
            (apps(ListMode::BlockListed, &[r"C:\Games"]), "Some apps are blocked"),
            (apps(ListMode::BlockAll, &[]), "No apps are available"),
            (sound(true, Some(40)), "Sound is turned off"),
            (sound(false, Some(0)), "Sound is turned off"),
            (sound(false, Some(40)), "The sound can't be louder than 40%"),
            (
                RuleSet {
                    screen: ScreenRules { no_sign_out: true, ..ScreenRules::default() },
                    ..RuleSet::default()
                },
                "Ctrl+Alt+Del offers fewer choices",
            ),
            (
                limit(90, LimitAction::ShutDown),
                "You can use this PC for 1 hour 30 minutes a day, then it shuts down",
            ),
            (
                limit(120, LimitAction::SignOut),
                "You can use this PC for 2 hours a day, then you are signed out",
            ),
            (limit(1, LimitAction::Lock), "You can use this PC for 1 minute a day, then it locks"),
            (limit(0, LimitAction::Lock), "You can't use this PC today"),
        ] {
            assert_eq!(rules.summary(), [expected]);
            assert!(!rules.is_unrestricted(), "{expected}");
        }
        let lines = RuleSet { devices, ..RuleSet::default() }.summary();
        assert_eq!(
            lines,
            [
                "USB drives are blocked",
                "CDs and DVDs are blocked",
                "Printing is turned off",
                "Task Manager is turned off",
            ],
        );
    }

    #[test]
    fn without_the_internet_websites_need_no_line() {
        let mut rules = sites(ListMode::OnlyListed, &["a.com"]);
        rules.sites.keywords = vec!["game".to_owned()];
        assert_eq!(
            rules.summary(),
            ["Only 1 website is available", "Pages with certain words in the title are blocked",],
        );
        rules.block_internet = true;
        assert_eq!(rules.summary(), ["The internet is turned off"]);
    }

    #[test]
    fn a_schedule_is_mentioned_last() {
        let mut rules = sound(true, None);
        rules.schedule = Some(WeeklySchedule::default());
        assert_eq!(
            rules.summary(),
            ["Sound is turned off", "These rules are only on at certain times"],
        );
    }

    #[test]
    fn what_is_blocked_is_never_named() {
        let mut rules = sites(ListMode::BlockListed, &["secret.com"]);
        rules.sites.keywords = vec!["secret".to_owned()];
        rules.apps = apps(ListMode::BlockListed, &["secret.exe"]).apps;
        assert!(!rules.summary().concat().to_lowercase().contains("secret"));
    }

    #[test]
    fn rules_of_a_silly_size_are_refused() {
        assert!(RuleSet { name: "ü".repeat(80), ..RuleSet::default() }.is_valid());
        assert!(!RuleSet { name: "ü".repeat(81), ..RuleSet::default() }.is_valid());
        let words = |count, length| {
            let mut rules = RuleSet::default();
            rules.sites.keywords = vec!["x".repeat(length); count];
            rules.is_valid()
        };
        assert!(words(5000, 10));
        assert!(!words(5001, 10) && !words(5000, 100));
        let long = OnBlock::ShowNotice("x".repeat(400_001));
        let sites = SitePolicy { on_block: long, ..SitePolicy::default() };
        assert!(!RuleSet { sites, ..RuleSet::default() }.is_valid());
        let mut too_long = limit(1441, LimitAction::Lock);
        assert!(!too_long.is_valid());
        too_long.limit.as_mut().unwrap().minutes = 1440;
        assert!(too_long.is_valid());
    }

    #[test]
    fn percentages_stop_at_a_hundred() {
        assert_eq!(Percent::new(100).map(Percent::get), Ok(100));
        assert_eq!(Percent::new(101), Err(OutOfRange { value: 101, max: 100 }));
    }
}
