//! A set of rules as the teacher writes it: what the dialog shows, and back.

use std::collections::HashSet;

use rw_policy::{
    apps::{self, AppPolicy, ListMode},
    limits::{COUNTDOWNS, DailyLimit, LimitAction, time_in_words},
    lists::Import,
    ruleset::{DeviceRules, Percent, RuleSet, ScreenRules, SoundRule},
    schedule::{DaySet, MinuteOfDay, Weekday, WeeklySchedule, WeeklyWindow},
    sites::{self, OnBlock, SitePolicy},
};

use crate::ui::RulesForm;

/// In the order of the dialog.
const MODES: [ListMode; 4] =
    [ListMode::Open, ListMode::BlockListed, ListMode::OnlyListed, ListMode::BlockAll];
const ACTIONS: [LimitAction; 6] = [
    LimitAction::SignOut,
    LimitAction::Lock,
    LimitAction::ShutDown,
    LimitAction::Restart,
    LimitAction::Sleep,
    LimitAction::Hibernate,
];
const MINUTES_PER_DAY: u32 = 24 * 60;
const LONGEST_NAME: usize = 80;

/// The parts of the dialog where something can be wrong, by their place in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Programs = 0,
    Websites = 1,
    Time = 3,
    When = 4,
}

/// Why rules can't be saved the way they are, and which part of the dialog it's about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub tab: Option<Tab>,
    pub text: String,
}

impl Problem {
    pub fn new(tab: impl Into<Option<Tab>>, text: impl Into<String>) -> Self {
        Self { tab: tab.into(), text: text.into() }
    }
}

/// A time of the week the way it is typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypedTime {
    /// From Monday to Sunday.
    pub days: [bool; 7],
    pub from: String,
    pub to: String,
}

impl Default for TypedTime {
    /// The mornings of a school week.
    fn default() -> Self {
        let days = [true, true, true, true, true, false, false];
        Self { days, from: "08:00".into(), to: "13:00".into() }
    }
}

/// Everything in the dialog.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub form: RulesForm,
    pub times: Vec<TypedTime>,
}

impl Draft {
    pub fn of(set: &RuleSet) -> Self {
        let usual = OnBlock::default();
        let (on_block, notice, instead) = match (&set.sites.on_block, &usual) {
            (OnBlock::CloseTab, OnBlock::ShowNotice(usual)) => (0, usual.as_str(), ""),
            (OnBlock::ShowNotice(text), _) => (1, text.as_str(), ""),
            (OnBlock::Redirect(address), OnBlock::ShowNotice(usual)) => {
                (2, usual.as_str(), address.as_str())
            }
            _ => (0, "", ""),
        };
        let loudest = set.sound.and_then(|sound| sound.loudest());
        let limit = set.limit.as_ref();
        let form = RulesForm {
            name: set.name.as_str().into(),
            apps_mode: place(&MODES, set.apps.mode),
            apps: apps::export(&set.apps.patterns).trim_end().into(),
            no_internet: set.block_internet,
            sites_mode: place(&MODES, set.sites.mode),
            sites: sites::export(&set.sites.patterns).trim_end().into(),
            words: set.sites.keywords.join("\n").into(),
            on_block,
            notice: notice.into(),
            instead: instead.into(),
            no_usb: set.devices.block_usb_storage,
            no_discs: set.devices.block_optical,
            no_printing: set.devices.block_printing,
            no_task_manager: set.devices.block_task_manager,
            no_lock: set.screen.no_lock,
            no_switching: set.screen.no_switch_user,
            no_sign_out: set.screen.no_sign_out,
            no_password_change: set.screen.no_password_change,
            sound: match loudest {
                None => 0,
                Some(0) => 2,
                Some(_) => 1,
            },
            loudest: f32::from(loudest.filter(|percent| *percent > 0).unwrap_or(40)),
            limited: limit.is_some(),
            minutes: limit.map_or(60, |limit| limit.minutes).to_string().into(),
            then: place(&ACTIONS, limit.map_or(LimitAction::Lock, |limit| limit.action)),
            countdown: limit.map_or(60, |limit| limit.countdown_secs) as f32,
            warning: match limit {
                Some(limit) => limit.warning.clone().unwrap_or_default().into(),
                None => "Please finish and save your work.".into(),
            },
            administrators: limit.is_some_and(|limit| limit.include_admins),
            timed: set.schedule.is_some(),
        };
        let windows = set.schedule.as_ref().map(|schedule| schedule.windows.as_slice());
        let mut times: Vec<TypedTime> =
            windows.unwrap_or_default().iter().map(TypedTime::of).collect();
        if times.is_empty() {
            times.push(TypedTime::default());
        }
        Self { form, times }
    }

    /// The rules that this describes, under this number.
    pub fn read(&self, id: u64) -> Result<RuleSet, Problem> {
        let form = &self.form;
        let name = form.name.trim();
        if name.is_empty() {
            return Err(Problem::new(None, "Give these rules a name first."));
        }
        if name.chars().count() > LONGEST_NAME {
            let text = format!("That name is too long. {LONGEST_NAME} characters fit.");
            return Err(Problem::new(None, text));
        }
        let set = RuleSet {
            id,
            name: name.to_owned(),
            block_internet: form.no_internet,
            apps: self.read_apps()?,
            sites: self.read_sites()?,
            devices: DeviceRules {
                block_usb_storage: form.no_usb,
                block_optical: form.no_discs,
                block_printing: form.no_printing,
                block_task_manager: form.no_task_manager,
            },
            screen: ScreenRules {
                no_lock: form.no_lock,
                no_password_change: form.no_password_change,
                no_sign_out: form.no_sign_out,
                no_switch_user: form.no_switching,
            },
            sound: match form.sound {
                1 => Some(SoundRule {
                    muted: false,
                    volume_percent: Percent::new(form.loudest.round().clamp(0.0, 100.0) as u8).ok(),
                }),
                2 => Some(SoundRule { muted: true, volume_percent: None }),
                _ => None,
            },
            limit: self.read_limit()?,
            schedule: self.read_schedule()?,
        };
        if set.is_valid() {
            Ok(set)
        } else {
            Err(Problem::new(None, "That is too much for one set of rules. Shorten the lists."))
        }
    }

    fn read_apps(&self) -> Result<AppPolicy, Problem> {
        let mode = mode(self.form.apps_mode);
        let read = apps::import(&self.form.apps);
        let patterns = list(Tab::Programs, mode, read, "Programs")?;
        Ok(AppPolicy { mode, patterns })
    }

    fn read_sites(&self) -> Result<SitePolicy, Problem> {
        let form = &self.form;
        let mode = mode(form.sites_mode);
        // Without the internet, nobody gets as far as the list.
        let in_use = if form.no_internet { ListMode::Open } else { mode };
        let patterns = list(Tab::Websites, in_use, sites::import(&form.sites), "Websites")?;
        let mut known = HashSet::new();
        let words = form.words.lines().map(str::trim).filter(|word| !word.is_empty());
        let keywords: Vec<String> =
            words.filter(|word| known.insert(word.to_lowercase())).map(str::to_owned).collect();
        let on_block = match form.on_block {
            1 if !form.notice.trim().is_empty() => OnBlock::ShowNotice(form.notice.trim().into()),
            1 => OnBlock::default(),
            2 => OnBlock::Redirect(form.instead.trim().into()),
            _ => OnBlock::CloseTab,
        };
        let policy = SitePolicy { mode, patterns, keywords, on_block };
        let leads_nowhere =
            matches!(policy.on_block, OnBlock::Redirect(_)) && policy.redirect_address().is_none();
        match leads_nowhere {
            false => Ok(policy),
            true if form.no_internet || policy.is_unrestricted() => {
                Ok(SitePolicy { on_block: OnBlock::CloseTab, ..policy })
            }
            true => Err(Problem::new(
                Tab::Websites,
                "Type the address of the page that opens instead, such as example.com/lesson.",
            )),
        }
    }

    fn read_limit(&self) -> Result<Option<DailyLimit>, Problem> {
        let form = &self.form;
        if !form.limited {
            return Ok(None);
        }
        let minutes = form.minutes.trim().parse::<u32>().ok();
        let Some(minutes) = minutes.filter(|minutes| *minutes <= MINUTES_PER_DAY) else {
            let text = format!("Type how many minutes a day, from 0 to {MINUTES_PER_DAY}.");
            return Err(Problem::new(Tab::Time, text));
        };
        let countdown = form.countdown.round().max(0.0) as u32;
        let warning = form.warning.trim();
        Ok(Some(DailyLimit {
            minutes,
            countdown_secs: countdown.clamp(*COUNTDOWNS.start(), *COUNTDOWNS.end()),
            warning: (!warning.is_empty()).then(|| warning.to_owned()),
            action: chosen(&ACTIONS, form.then).unwrap_or(LimitAction::Lock),
            include_admins: form.administrators,
        }))
    }

    fn read_schedule(&self) -> Result<Option<WeeklySchedule>, Problem> {
        if !self.form.timed {
            return Ok(None);
        }
        let several = self.times.len() > 1;
        let read = |(index, time): (usize, &TypedTime)| {
            time.read().map_err(|text| {
                let which = if several { format!("Time {}: ", index + 1) } else { String::new() };
                Problem::new(Tab::When, which + text)
            })
        };
        let windows = self.times.iter().enumerate().map(read).collect::<Result<Vec<_>, _>>()?;
        if windows.is_empty() {
            return Err(Problem::new(Tab::When, "Add a time, or choose “Always”."));
        }
        Ok(Some(WeeklySchedule { windows }))
    }
}

impl TypedTime {
    fn of(window: &WeeklyWindow) -> Self {
        Self {
            days: Weekday::ALL.map(|day| window.days.contains(day)),
            from: window.start.to_string(),
            to: window.end.to_string(),
        }
    }

    fn read(&self) -> Result<WeeklyWindow, &'static str> {
        let days: DaySet = Weekday::ALL
            .into_iter()
            .zip(self.days)
            .filter(|(_, on)| *on)
            .map(|(day, _)| day)
            .collect();
        if days.is_empty() {
            return Err("Choose at least one day.");
        }
        let time = |text: &str| text.parse::<MinuteOfDay>();
        let (Ok(start), Ok(end)) = (time(&self.from), time(&self.to)) else {
            return Err("Type when it starts and ends, such as 08:30.");
        };
        if start == end && start.get() != 0 {
            return Err("It starts when it ends. For a whole day, type 00:00 twice.");
        }
        Ok(WeeklyWindow { days, start, end })
    }
}

fn place<T: PartialEq>(all: &[T], one: T) -> i32 {
    all.iter().position(|other| *other == one).unwrap_or(0) as i32
}

fn chosen<T: Copy>(all: &[T], index: i32) -> Option<T> {
    usize::try_from(index).ok().and_then(|index| all.get(index)).copied()
}

fn mode(index: i32) -> ListMode {
    chosen(&MODES, index).unwrap_or_default()
}

/// The entries of a list. It only has to be right if the mode uses it.
fn list<P: PartialEq, E: std::fmt::Display>(
    tab: Tab,
    mode: ListMode,
    read: Import<P, E>,
    things: &str,
) -> Result<Vec<P>, Problem> {
    let is_used = matches!(mode, ListMode::BlockListed | ListMode::OnlyListed);
    if is_used && let Some((line, error)) = read.errors.first() {
        return Err(Problem::new(tab, format!("{things}, line {line}: {error}.")));
    }
    if is_used && read.patterns.is_empty() {
        let other = if mode == ListMode::BlockListed { "All" } else { "None" };
        return Err(Problem::new(
            tab,
            format!("{things}: the list is empty. Choose “{other}” then."),
        ));
    }
    let mut patterns = Vec::with_capacity(read.patterns.len());
    for pattern in read.patterns {
        if !patterns.contains(&pattern) {
            patterns.push(pattern);
        }
    }
    Ok(patterns)
}

/// What came of adding entries to a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    pub text: String,
    /// How many are new.
    pub count: usize,
    /// The first line that couldn't be read and why, and how many there are.
    pub unread: Option<(String, usize)>,
}

/// Puts the programs of another list below those that are there already.
pub fn add_programs(text: &str, more: &str) -> Added {
    add(text, apps::import(text).patterns, apps::import(more), |pattern| {
        apps::export(std::slice::from_ref(pattern))
    })
}

/// The same for websites.
pub fn add_websites(text: &str, more: &str) -> Added {
    add(text, sites::import(text).patterns, sites::import(more), |pattern| {
        sites::export(std::slice::from_ref(pattern))
    })
}

fn add<P: PartialEq, E: std::fmt::Display>(
    text: &str,
    mut known: Vec<P>,
    more: Import<P, E>,
    write: impl Fn(&P) -> String,
) -> Added {
    let before = known.len();
    let mut text = text.trim_end().to_owned();
    for pattern in more.patterns {
        if !known.contains(&pattern) {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(write(&pattern).trim_end());
            known.push(pattern);
        }
    }
    let first = more.errors.first().map(|(line, error)| format!("line {line}: {error}"));
    Added {
        text,
        count: known.len() - before,
        unread: first.map(|first| (first, more.errors.len())),
    }
}

/// What rules do, for the teacher who chooses among them.
pub fn summary(set: &RuleSet) -> String {
    let mut parts = Vec::new();
    if set.block_internet {
        parts.push("No internet".to_owned());
    } else {
        parts.extend(in_short(set.sites.mode, set.sites.patterns.len(), "website"));
        let words: Vec<&String> = set.sites.keywords.iter().collect();
        match words.as_slice() {
            [] => {}
            [word] => parts.push(format!("No pages about “{word}”")),
            many => parts.push(format!("No pages with {} words", many.len())),
        }
    }
    parts.extend(in_short(set.apps.mode, set.apps.patterns.len(), "program"));
    let devices = [
        (set.devices.block_usb_storage, "USB drives"),
        (set.devices.block_optical, "CDs"),
        (set.devices.block_printing, "printing"),
        (set.devices.block_task_manager, "Task Manager"),
    ];
    let devices: Vec<&str> =
        devices.into_iter().filter(|(is_blocked, _)| *is_blocked).map(|(_, name)| name).collect();
    match devices.as_slice() {
        [] => {}
        [only] => parts.push(format!("No {only}")),
        [others @ .., last] => parts.push(format!("No {} or {last}", others.join(", "))),
    }
    if !set.screen.is_unrestricted() {
        parts.push("Fewer choices after Ctrl+Alt+Del".into());
    }
    match set.sound.and_then(|sound| sound.loudest()) {
        None => {}
        Some(0) => parts.push("Silent".into()),
        Some(percent) => parts.push(format!("No louder than {percent}%")),
    }
    parts.extend(set.limit.as_ref().map(|limit| match limit.minutes {
        0 => "No time at all".to_owned(),
        minutes => format!("{} a day", time_in_words(minutes)),
    }));
    if parts.is_empty() {
        return "Restricts nothing yet".into();
    }
    parts.extend(set.schedule.as_ref().map(|schedule| match schedule.windows.as_slice() {
        [only] => format!("{} {} to {}", days_in_words(only.days), only.start, only.end),
        many => format!("At {} times of the week", many.len()),
    }));
    parts.join(" · ")
}

fn in_short(mode: ListMode, count: usize, thing: &str) -> Option<String> {
    let things = if count == 1 { thing.to_owned() } else { format!("{thing}s") };
    match mode {
        ListMode::Open => None,
        ListMode::BlockListed => Some(format!("{count} {things} blocked")),
        ListMode::OnlyListed => Some(format!("Only {count} {things}")),
        ListMode::BlockAll => Some(format!("No {thing}s")),
    }
}

/// Such as "Mon–Fri", "Sat, Sun" or "Every day".
fn days_in_words(days: DaySet) -> String {
    const NAMES: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    if days == DaySet::EVERY_DAY {
        return "Every day".into();
    }
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for day in days.iter().map(|day| day as usize) {
        match runs.last_mut() {
            Some((_, last)) if *last + 1 == day => *last = day,
            _ => runs.push((day, day)),
        }
    }
    let run = |(first, last): (usize, usize)| match last - first {
        0 => NAMES[first].to_owned(),
        1 => format!("{}, {}", NAMES[first], NAMES[last]),
        _ => format!("{}–{}", NAMES[first], NAMES[last]),
    };
    runs.into_iter().map(run).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use rw_policy::{apps::AppPattern, sites::SitePattern};

    use super::*;

    fn draft(change: impl FnOnce(&mut RulesForm)) -> Draft {
        let mut draft = Draft::of(&RuleSet { name: "Exam".into(), ..RuleSet::default() });
        change(&mut draft.form);
        draft
    }

    fn problem(change: impl FnOnce(&mut RulesForm)) -> (Option<Tab>, String) {
        let Problem { tab, text } = draft(change).read(1).unwrap_err();
        (tab, text)
    }

    fn programs(names: &[&str]) -> Vec<AppPattern> {
        names.iter().map(|name| AppPattern::parse(name).unwrap()).collect()
    }

    fn websites(names: &[&str]) -> Vec<SitePattern> {
        names.iter().map(|name| SitePattern::parse(name).unwrap()).collect()
    }

    fn everything() -> RuleSet {
        let window = |days: &[Weekday], from: &str, to: &str| WeeklyWindow {
            days: days.iter().copied().collect(),
            start: from.parse().unwrap(),
            end: to.parse().unwrap(),
        };
        RuleSet {
            id: 7,
            name: "Mocks".into(),
            block_internet: false,
            apps: AppPolicy {
                mode: ListMode::OnlyListed,
                patterns: programs(&["winword.exe", r"C:\Program Files\Graphs", "#1 Quiz.exe"]),
            },
            sites: SitePolicy {
                mode: ListMode::BlockListed,
                patterns: websites(&["example.com/games", "*.play.example"]),
                keywords: vec!["games".into(), "free play".into()],
                on_block: OnBlock::Redirect("school.example/mocks".into()),
            },
            devices: DeviceRules { block_usb_storage: true, ..DeviceRules::default() },
            screen: ScreenRules { no_switch_user: true, ..ScreenRules::default() },
            sound: Some(SoundRule {
                muted: false,
                volume_percent: Some(Percent::new(30).unwrap()),
            }),
            limit: Some(DailyLimit {
                minutes: 90,
                countdown_secs: 120,
                warning: Some("Finish the question you're on.".into()),
                action: LimitAction::SignOut,
                include_admins: true,
            }),
            schedule: Some(WeeklySchedule {
                windows: vec![
                    window(&[Weekday::Monday, Weekday::Friday], "08:30", "12:00"),
                    window(&[Weekday::Sunday], "22:00", "06:00"),
                ],
            }),
        }
    }

    #[test]
    fn rules_come_back_the_way_they_were() {
        let on_block = |on_block| {
            let sites = SitePolicy { on_block, ..everything().sites };
            RuleSet { sites, ..everything() }
        };
        for set in [
            everything(),
            on_block(OnBlock::CloseTab),
            on_block(OnBlock::ShowNotice("Not now, please.".into())),
            RuleSet {
                block_internet: true,
                sound: Some(SoundRule { muted: true, volume_percent: None }),
                limit: None,
                schedule: None,
                ..everything()
            },
            RuleSet { id: 7, name: "Free time".into(), ..RuleSet::default() },
        ] {
            assert_eq!(Draft::of(&set).read(7).as_ref(), Ok(&set));
            // Opening it again shows the same, or leaving would ask for nothing.
            assert_eq!(Draft::of(&set), Draft::of(&set.clone()));
        }
    }

    #[test]
    fn the_rules_to_start_with_can_be_opened_and_saved() {
        for set in rw_console::RulesSettings::default().sets {
            assert_eq!(Draft::of(&set).read(set.id), Ok(set));
        }
    }

    #[test]
    fn a_name_is_needed() {
        assert_eq!(problem(|form| form.name = "  ".into()).0, None);
        assert!(problem(|form| form.name = "x".repeat(81).into()).1.contains("too long"));
        assert_eq!(draft(|form| form.name = " Exam ".into()).read(1).unwrap().name, "Exam");
    }

    #[test]
    fn lists_have_to_make_sense_if_they_are_used() {
        let (tab, text) = problem(|form| {
            (form.apps_mode, form.apps) = (1, "game.exe\n\n*\n".into());
        });
        assert_eq!(tab, Some(Tab::Programs));
        assert!(text.starts_with("Programs, line 3: this matches every program"), "{text}");
        let (tab, text) = problem(|form| (form.sites_mode, form.sites) = (2, "ftp://a.b".into()));
        assert_eq!(tab, Some(Tab::Websites));
        assert!(text.starts_with("Websites, line 1: only http"), "{text}");

        assert!(problem(|form| form.apps_mode = 1).1.contains("“All”"));
        assert!(problem(|form| form.sites_mode = 2).1.contains("“None”"));

        // What isn't used can't be in the way, and the readable part of it stays.
        let set = draft(|form| form.apps = "game.exe\n*".into()).read(1).unwrap();
        assert_eq!(set.apps.patterns, programs(&["game.exe"]));
        let set = draft(|form| (form.no_internet, form.sites_mode) = (true, 1)).read(1).unwrap();
        assert_eq!((set.block_internet, set.sites.mode), (true, ListMode::BlockListed));
    }

    #[test]
    fn entries_count_once() {
        let set = draft(|form| {
            (form.apps_mode, form.apps) = (1, "a.exe\nb.exe\na.exe".into());
            form.words = " games \n\nGames\nquiz".into();
        });
        let set = set.read(1).unwrap();
        assert_eq!(set.apps.patterns, programs(&["a.exe", "b.exe"]));
        assert_eq!(set.sites.keywords, ["games", "quiz"]);
    }

    #[test]
    fn another_page_has_to_be_on_the_web() {
        let sent_to = |address: &str, sites: &str| {
            draft(|form| {
                (form.on_block, form.instead) = (2, address.into());
                (form.sites_mode, form.sites) = (i32::from(!sites.is_empty()), sites.into());
            })
            .read(1)
            .map(|set| set.sites.on_block)
        };
        let ok = |address: &str| Ok(OnBlock::Redirect(address.into()));
        assert_eq!(sent_to(" school.example/lesson ", "a.b"), ok("school.example/lesson"));
        for nowhere in ["", "javascript:alert(1)"] {
            assert_eq!(sent_to(nowhere, "a.b").unwrap_err().tab, Some(Tab::Websites));
            // Nothing is blocked, so nothing needs a place to go to.
            assert_eq!(sent_to(nowhere, ""), Ok(OnBlock::CloseTab));
        }
        let quiet = draft(|form| (form.on_block, form.notice) = (1, " ".into())).read(1).unwrap();
        assert_eq!(quiet.sites.on_block, OnBlock::default());
    }

    #[test]
    fn time_is_a_number_of_minutes() {
        let minutes = |text: &str| {
            let draft = draft(|form| (form.limited, form.minutes) = (true, text.into()));
            draft.read(1).map(|set| set.limit.unwrap().minutes).ok()
        };
        assert_eq!([" 45 ", "0", "1440"].map(minutes), [Some(45), Some(0), Some(1440)]);
        assert_eq!(["", "an hour", "1441", "-5", "1.5"].map(minutes), [None; 5]);
        // It doesn't matter as long as there is no limit.
        assert_eq!(draft(|form| form.minutes = "soon".into()).read(1).unwrap().limit, None);
    }

    #[test]
    fn times_of_the_week_are_checked() {
        let time = |days: [u8; 7], from: &str, to: &str| {
            let days = days.map(|on| on == 1);
            TypedTime { days, from: from.into(), to: to.into() }
        };
        let read = |times: Vec<TypedTime>| {
            let mut draft = draft(|form| form.timed = true);
            draft.times = times;
            draft.read(1).map(|set| set.schedule.unwrap().windows)
        };
        let week = [1, 1, 1, 1, 1, 0, 0];
        let windows = read(vec![time(week, "8", "13.15"), time([1; 7], "0:00", "24:00")]).unwrap();
        let hours: Vec<String> =
            windows.iter().map(|window| format!("{} to {}", window.start, window.end)).collect();
        assert_eq!(hours, ["08:00 to 13:15", "00:00 to 00:00"]);

        for (wrong, part) in [
            (time([0; 7], "8:00", "9:00"), "at least one day"),
            (time(week, "8:00", ""), "such as 08:30"),
            (time(week, "9:00", "9:00"), "whole day"),
        ] {
            let Problem { tab, text } = read(vec![wrong.clone()]).unwrap_err();
            assert_eq!(tab, Some(Tab::When));
            assert!(text.contains(part) && !text.starts_with("Time"), "{text}");
            let second = read(vec![time(week, "8", "9"), wrong]).unwrap_err().text;
            assert_eq!(second, format!("Time 2: {text}"));
        }
        assert_eq!(read(Vec::new()).unwrap_err().tab, Some(Tab::When));
        // A row to start with is there before anyone asks for times.
        assert_eq!(draft(|_| ()).times, [TypedTime::default()]);
        assert!(TypedTime::default().read().is_ok());
    }

    #[test]
    fn a_huge_list_is_too_much() {
        let many = (0..5001).map(|n| format!("site{n}.example\n")).collect::<String>();
        let (tab, text) = problem(|form| (form.sites_mode, form.sites) = (1, many.into()));
        assert_eq!(tab, None);
        assert!(text.contains("too much"), "{text}");
    }

    #[test]
    fn another_list_goes_below() {
        let added =
            add_websites("a.example\n", "# Games\nb.example\nA.example\n\nhttps://c.example\n");
        assert_eq!(
            added,
            Added { text: "a.example\nb.example\nc.example".into(), count: 2, unread: None }
        );
        let added = add_programs("", "game.exe\n*\n\nbad?|name\n");
        assert_eq!((added.text.as_str(), added.count), ("game.exe", 1));
        let (first, count) = added.unread.unwrap();
        assert!(first.starts_with("line 2: ") && count == 2, "{first}");
        // What someone is still typing stays as it is.
        assert_eq!(add_programs("*\n", "game.exe").text, "*\ngame.exe");
    }

    #[test]
    fn a_summary_fits_on_a_line() {
        let summaries: Vec<String> =
            rw_console::RulesSettings::default().sets.iter().map(summary).collect();
        assert_eq!(
            summaries,
            [
                "No internet · No USB drives, CDs, printing or Task Manager · Silent",
                "No pages about “games” · 4 programs blocked",
                "Silent",
                "1 hour a day",
            ]
        );
        assert_eq!(
            summary(&everything()),
            "2 websites blocked · No pages with 2 words · Only 3 programs · No USB drives · Fewer \
             choices after Ctrl+Alt+Del · No louder than 30% · 1 hour 30 minutes a day · At 2 times \
             of the week"
        );
        assert_eq!(summary(&RuleSet::default()), "Restricts nothing yet");
        let window = TypedTime::default().read().unwrap();
        let mornings = RuleSet {
            sites: SitePolicy {
                mode: ListMode::OnlyListed,
                patterns: websites(&["a.example"]),
                ..SitePolicy::default()
            },
            apps: AppPolicy { mode: ListMode::BlockAll, patterns: Vec::new() },
            schedule: Some(WeeklySchedule { windows: vec![window] }),
            ..RuleSet::default()
        };
        assert_eq!(summary(&mornings), "Only 1 website · No programs · Mon–Fri 08:00 to 13:00");
    }

    #[test]
    fn days_are_put_together() {
        use Weekday::*;
        let words = |days: &[Weekday]| days_in_words(days.iter().copied().collect());
        assert_eq!(words(&Weekday::ALL), "Every day");
        assert_eq!(words(&[Monday, Tuesday, Wednesday, Friday]), "Mon–Wed, Fri");
        assert_eq!(words(&[Saturday, Sunday]), "Sat, Sun");
        assert_eq!(words(&[Tuesday]), "Tue");
    }
}
