//! Rules are sent to student PCs with postcard and saved there as TOML. Both
//! must bring back exactly what went in, and refuse what could never be made.

use std::fmt::Debug;

use proptest::{option, prelude::*};
use rw_policy::{
    apps::{AppPattern, AppPolicy, BlockReason, ListMode, Verdict},
    limits::{DailyLimit, LimitAction, LimitStep, LimitTimer, UsageClock},
    ruleset::{DeviceRules, Percent, RuleSet, SoundRule},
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
    (basics, any_apps(), any_sites(), any_devices(), extras).prop_map(
        |((id, name, block_internet), apps, sites, devices, (sound, limit, schedule))| RuleSet {
            id,
            name,
            block_internet,
            apps,
            sites,
            devices,
            sound,
            limit,
            schedule,
        },
    )
}
