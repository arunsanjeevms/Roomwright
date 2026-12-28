//! Rules are sent to student PCs with postcard and saved there as TOML. Both
//! must bring back exactly what went in, and refuse what could never be made.

use std::{fmt::Debug, time::Duration};

use proptest::{option, prelude::*};
use rw_policy::{
    apps::{AppPattern, AppPolicy, BlockReason, ListMode, Verdict},
    limits::{DailyLimit, LimitAction, LimitStep, LimitTimer, UsageClock},
    password::HashedPassword,
    ruleset::{DeviceRules, Percent, RuleSet, ScreenRules, SoundRule},
    schedule::{DaySet, MinuteOfDay, Weekday, WeeklySchedule, WeeklyWindow},
    sites::{BrowserLists, OnBlock, SitePattern, SitePolicy},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// TOML needs a table at the top, which not every type is.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Holder<T> {
    value: T,
}

fn check_both_formats<T>(value: T) -> Result<(), TestCaseError>
where
    T: Debug + PartialEq + Serialize + DeserializeOwned,
{
    let holder = Holder { value };
    let bytes = postcard::to_stdvec(&holder).unwrap();
    prop_assert_eq!(&postcard::from_bytes::<Holder<T>>(&bytes).unwrap(), &holder);
    let text = toml::to_string(&holder).unwrap();
    prop_assert_eq!(&toml::from_str::<Holder<T>>(&text).unwrap(), &holder);
    Ok(())
}

fn any_mode() -> impl Strategy<Value = ListMode> {
    use ListMode::*;
    prop::sample::select(vec![Open, BlockListed, OnlyListed, BlockAll])
}

fn any_apps() -> impl Strategy<Value = AppPolicy> {
    let pattern = r"[a-zé]{1,8}\*?\.exe|C:\\[A-Za-z ]{1,8}\\\*|\\\\server\\[a-z]{1,8}";
    let pattern = pattern.prop_map(|text| AppPattern::parse(&text).unwrap());
    (any_mode(), prop::collection::vec(pattern, 0..4))
        .prop_map(|(mode, patterns)| AppPolicy { mode, patterns })
}

fn any_on_block() -> impl Strategy<Value = OnBlock> {
    prop_oneof![
        any::<String>().prop_map(OnBlock::ShowNotice),
        any::<String>().prop_map(OnBlock::Redirect),
        Just(OnBlock::CloseTab),
    ]
}

fn any_sites() -> impl Strategy<Value = SitePolicy> {
    let pattern = r"([a-z]{1,5}\.)?[a-zé]{1,8}\.test(:[1-9][0-9]{0,3})?(/[a-zA-Z]{1,5})?";
    let pattern = pattern.prop_map(|text| SitePattern::parse(&text).unwrap());
    let patterns = prop::collection::vec(pattern, 0..4);
    let keywords = prop::collection::vec(any::<String>(), 0..3);
    (any_mode(), patterns, keywords, any_on_block()).prop_map(
        |(mode, patterns, keywords, on_block)| SitePolicy { mode, patterns, keywords, on_block },
    )
}

fn any_devices() -> impl Strategy<Value = DeviceRules> {
    any::<[bool; 4]>().prop_map(|[usb, optical, printing, task_manager]| DeviceRules {
        block_usb_storage: usb,
        block_optical: optical,
        block_printing: printing,
        block_task_manager: task_manager,
    })
}

fn any_screen() -> impl Strategy<Value = ScreenRules> {
    any::<[bool; 4]>().prop_map(|[lock, password_change, sign_out, switch_user]| ScreenRules {
        no_lock: lock,
        no_password_change: password_change,
        no_sign_out: sign_out,
        no_switch_user: switch_user,
    })
}

fn any_sound() -> impl Strategy<Value = SoundRule> {
    let percent = (0u8..=100).prop_map(|percent| Percent::new(percent).unwrap());
    (any::<bool>(), option::of(percent))
        .prop_map(|(muted, volume_percent)| SoundRule { muted, volume_percent })
}

fn any_action() -> impl Strategy<Value = LimitAction> {
    use LimitAction::*;
    prop::sample::select(vec![SignOut, Lock, ShutDown, Restart, Sleep, Hibernate])
}

fn any_limit() -> impl Strategy<Value = DailyLimit> {
    (any::<u32>(), any::<u32>(), any::<Option<String>>(), any_action(), any::<bool>()).prop_map(
        |(minutes, countdown_secs, warning, action, include_admins)| DailyLimit {
            minutes,
            countdown_secs,
            warning,
            action,
            include_admins,
        },
    )
}

fn any_schedule() -> impl Strategy<Value = WeeklySchedule> {
    let minute = || (0u16..1440).prop_map(|minute| MinuteOfDay::new(minute).unwrap());
    let days = prop::sample::subsequence(Weekday::ALL.to_vec(), 0..=7);
    let window = (days, minute(), minute()).prop_map(|(days, start, end)| WeeklyWindow {
        days: days.into_iter().collect(),
        start,
        end,
    });
    prop::collection::vec(window, 0..4).prop_map(|windows| WeeklySchedule { windows })
}

fn any_rules() -> impl Strategy<Value = RuleSet> {
    let basics = (any::<u64>(), any::<String>(), any::<bool>());
    let extras = (option::of(any_sound()), option::of(any_limit()), option::of(any_schedule()));
    let pc = (any_devices(), any_screen());
    (basics, any_apps(), any_sites(), pc, extras).prop_map(|(basics, apps, sites, pc, extras)| {
        let ((id, name, block_internet), (devices, screen)) = (basics, pc);
        let (sound, limit, schedule) = extras;
        RuleSet { id, name, block_internet, apps, sites, devices, screen, sound, limit, schedule }
    })
}

proptest! {
    #[test]
    fn rules_come_back_unchanged(rules in any_rules()) {
        check_both_formats(rules)?;
    }

    #[test]
    fn answers_come_back_unchanged(sites in any_sites(), action in any_action(), text: String) {
        check_both_formats::<BrowserLists>(sites.browser_lists())?;
        for reason in [
            BlockReason::Pattern(text.clone()),
            BlockReason::Keyword(text),
            BlockReason::Mode(sites.mode),
        ] {
            check_both_formats(Verdict::Blocked(reason))?;
        }
        for step in [
            LimitStep::Fine { remaining: std::time::Duration::from_millis(90_500) },
            LimitStep::Warn,
            LimitStep::Countdown { seconds_left: 30 },
            LimitStep::ActNow(action),
        ] {
            check_both_formats(step)?;
        }
    }

    /// The latest sample is left out on purpose, so what comes back can only be
    /// compared from the second time on.
    #[test]
    fn usage_comes_back_unchanged(
        samples in prop::collection::vec((0..12, any::<bool>()), 0..40),
        limit in any_limit(),
    ) {
        let (mut clock, mut timer) = (UsageClock::default(), LimitTimer::default());
        let limit = DailyLimit { minutes: limit.minutes % 8, ..limit };
        for (index, (day, is_active)) in samples.into_iter().enumerate() {
            let now_ms = index as u64 * 45_000;
            clock.record(day, now_ms, is_active);
            timer.step(&limit, Duration::ZERO, &clock, now_ms);
        }
        let saved = toml::to_string(&Holder { value: (&clock, &timer) }).unwrap();
        let loaded: Holder<(UsageClock, LimitTimer)> = toml::from_str(&saved).unwrap();
        prop_assert_eq!(loaded.value.0.used(), clock.used());
        check_both_formats(loaded.value)?;
    }

    /// Students see no lines exactly when nothing is restricted.
    #[test]
    fn the_summary_and_the_rules_agree(rules in any_rules()) {
        prop_assert_eq!(rules.summary().is_empty(), rules.is_unrestricted());
    }

    #[test]
    fn damaged_messages_never_panic(bytes: Vec<u8>, text: String) {
        let _ = postcard::from_bytes::<RuleSet>(&bytes);
        let _ = postcard::from_bytes::<(UsageClock, LimitTimer)>(&bytes);
        let _ = toml::from_str::<RuleSet>(&text);
        let _ = HashedPassword::try_from(text);
    }
}

#[test]
fn the_highest_id_survives() {
    check_both_formats(RuleSet { id: u64::MAX, ..RuleSet::default() }).unwrap();
}

#[test]
fn a_saved_file_reads_well_and_may_leave_things_out() {
    let text = r#"
        name = "Maths test"
        [apps]
        mode = "only-listed"
        patterns = ["calc.exe", 'C:\Maths\*']
        [sites]
        mode = "block-all"
        on-block = "ignored, because the field is called on_block"
        on_block = "close-tab"
        [sound]
        volume_percent = 40
        [[schedule.windows]]
        days = ["monday", "friday"]
        start = 540
        end = 600
    "#;
    let rules: RuleSet = toml::from_str(text).unwrap();
    assert_eq!(rules.apps.patterns.len(), 2);
    assert_eq!(rules.sites.on_block, OnBlock::CloseTab);
    let window = &rules.schedule.as_ref().unwrap().windows[0];
    assert_eq!(window.days, DaySet::from(vec![Weekday::Friday, Weekday::Monday]));
    assert_eq!(rules.limit, None);
    assert_eq!(toml::from_str::<RuleSet>("").unwrap(), RuleSet::default());
}

#[test]
fn values_that_could_never_be_made_are_refused() {
    fn read<T: DeserializeOwned>(value: &str) -> Result<T, String> {
        let text = format!("value = {value}");
        toml::from_str(&text).map(|holder: Holder<T>| holder.value).map_err(|e| e.to_string())
    }
    assert!(read::<MinuteOfDay>("1439").is_ok());
    assert!(read::<MinuteOfDay>("1440").unwrap_err().contains("the most allowed is 1439"));
    assert!(read::<Percent>("100").is_ok());
    assert!(read::<Percent>("101").unwrap_err().contains("the most allowed is 100"));
    assert!(read::<AppPattern>("'*.exe'").unwrap_err().contains("matches every program"));
    assert!(read::<SitePattern>("'com'").unwrap_err().contains("every website"));
    assert!(read::<Weekday>("'someday'").is_err());

    assert!(postcard::from_bytes::<MinuteOfDay>(&postcard::to_stdvec(&1440u16).unwrap()).is_err());
    assert!(postcard::from_bytes::<Percent>(&postcard::to_stdvec(&101u8).unwrap()).is_err());
    assert!(postcard::from_bytes::<AppPattern>(&postcard::to_stdvec("*").unwrap()).is_err());
    assert!(postcard::from_bytes::<SitePattern>(&postcard::to_stdvec("com").unwrap()).is_err());
}
