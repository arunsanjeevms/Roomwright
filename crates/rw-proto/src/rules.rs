//! Rules for a PC: what a student may use there, and for how long.

use rw_policy::{limits::LimitAction, password::HashedPassword, ruleset::RuleSet};
use serde::{Deserialize, Serialize};

use crate::PowerAction;

/// The most minutes that can be given at once, which is a whole day.
pub const MOST_MINUTES: u16 = 24 * 60;
const LONGEST_ZONE: usize = 100;

/// Rules as they arrive at a PC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    pub set: RuleSet,
    /// The school's time zone, such as "Europe/Berlin". Every student can change the
    /// one of their own PC.
    pub time_zone: String,
    /// When they go away by themselves, in seconds since 1970.
    pub until: Option<i64>,
    /// Lets a teacher give more time at the PC itself.
    pub password: Option<HashedPassword>,
}

/// A PC has one set of rules at a time, or none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RulesCommand {
    /// Takes the place of other rules, whoever set them. These stay after a restart
    /// and while no console is connected. Rules that go away by themselves only cover
    /// up the ones before them.
    Use(Box<Rules>),
    /// The ones that they covered up apply again.
    TakeAway,
    /// Lets the rules rest without forgetting them, or ends that.
    Pause(bool),
    /// Gives whoever is signed in this many more minutes today.
    MoreTime(u16),
}

impl RulesCommand {
    /// Whether it makes sense. A console that follows the rules never sends one that
    /// doesn't.
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Use(rules) => rules.set.is_valid() && rules.time_zone.len() <= LONGEST_ZONE,
            Self::MoreTime(minutes) => (1..=MOST_MINUTES).contains(minutes),
            Self::TakeAway | Self::Pause(_) => true,
        }
    }
}

/// How things stand with the rules of one PC. Every console is told.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesState {
    pub rules: Option<RulesInPlace>,
    /// What this PC couldn't do, each as a sentence.
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesInPlace {
    pub id: u64,
    pub name: String,
    /// Who set them.
    pub from: String,
    pub until: Option<i64>,
    /// The usual rules that apply again after these, if there are any.
    pub then: Option<String>,
    pub paused: bool,
    /// Whether they apply right now. They may only be meant for certain times.
    pub on: bool,
    /// How many minutes the signed-in user has left today, if that is limited.
    pub minutes_left: Option<u32>,
}

/// Something that the rules didn't let a student use.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Blocked {
    /// A program, by the name that people know it by.
    Program(String),
    /// A website, by its name such as "example.com".
    Site(String),
    /// A page with this word in its title.
    Word(String),
}

impl From<LimitAction> for PowerAction {
    fn from(action: LimitAction) -> Self {
        match action {
            LimitAction::SignOut => Self::SignOut,
            LimitAction::Lock => Self::Lock,
            LimitAction::ShutDown => Self::ShutDown,
            LimitAction::Restart => Self::Restart,
            LimitAction::Sleep => Self::Sleep,
            LimitAction::Hibernate => Self::Hibernate,
        }
    }
}

#[cfg(test)]
mod tests {
    use rw_policy::limits::DailyLimit;

    use super::*;

    fn rules(set: RuleSet) -> RulesCommand {
        let time_zone = "Europe/Berlin".into();
        RulesCommand::Use(Box::new(Rules { set, time_zone, until: None, password: None }))
    }

    #[test]
    fn only_sensible_rules_are_valid() {
        let limit = |countdown_secs| {
            let action = LimitAction::Lock;
            let limit = DailyLimit {
                minutes: 60,
                countdown_secs,
                warning: None,
                action,
                include_admins: true,
            };
            rules(RuleSet { limit: Some(limit), ..RuleSet::default() })
        };
        assert!(rules(RuleSet::default()).is_valid());
        assert!(limit(15).is_valid() && limit(300).is_valid());
        assert!(!limit(14).is_valid() && !limit(301).is_valid());
        assert!(RulesCommand::MoreTime(10).is_valid());
        assert!(!RulesCommand::MoreTime(0).is_valid());
        assert!(!RulesCommand::MoreTime(MOST_MINUTES + 1).is_valid());
    }

    #[test]
    fn rules_survive_the_trip() {
        let password = Some(HashedPassword::new("open sesame", [3; 16]).unwrap());
        let set =
            RuleSet { id: 7, name: "Exam".into(), block_internet: true, ..RuleSet::default() };
        let rules = Rules { set, time_zone: "Asia/Kolkata".into(), until: Some(1), password };
        let command = RulesCommand::Use(Box::new(rules));
        let bytes = crate::encode(&command).unwrap();
        assert_eq!(crate::decode::<RulesCommand>(&bytes).unwrap(), command);
    }
}
