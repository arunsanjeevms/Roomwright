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
