//! Rules for a PC: what a student may use there, and for how long.

use rw_policy::{limits::LimitAction, password::HashedPassword, ruleset::RuleSet};
use serde::{Deserialize, Serialize};

use crate::{PowerAction, PublicKey};

/// The most minutes that can be given at once, which is a whole day.
pub const MOST_MINUTES: u16 = 24 * 60;
const LONGEST_ZONE: usize = 100;

/// Rules as they arrive at a PC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    /// The console that keeps them.
    pub library: PublicKey,
    /// Changes whenever they do. Only that console knows more about it.
    pub edition: u32,
    pub set: RuleSet,
    /// The school's time zone, such as "Europe/Berlin". Every student can change the
    /// one of their own PC.
    pub time_zone: String,
    /// When they go away by themselves, in seconds since 1970.
    pub until: Option<i64>,
    /// Lets a teacher give more time at the PC itself.
    pub password: Option<HashedPassword>,
}

impl Rules {
    pub fn version(&self) -> RulesVersion {
        RulesVersion { library: self.library, id: self.set.id, edition: self.edition }
    }
}

/// Which rules these are. Another console may use the same number for others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesVersion {
    pub library: PublicKey,
    pub id: u64,
    pub edition: u32,
}

impl RulesVersion {
    /// Whether these are the same rules, before or after a change.
    pub fn is_same_set(&self, other: &Self) -> bool {
        (self.library, self.id) == (other.library, other.id)
    }
}

/// A PC has one set of rules at a time, or none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RulesCommand {
    /// Takes the place of other rules, whoever set them. These stay after a restart
    /// and while no console is connected. Rules that go away by themselves only cover
    /// up the ones before them.
    Use(Box<Rules>),
    /// A teacher has changed these rules. They take the place of what the PC has of
    /// them, for as long as that was to stay. If it has none, nothing happens.
    Update(Box<Rules>),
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
            Self::Use(rules) | Self::Update(rules) => {
                rules.set.is_valid() && rules.time_zone.len() <= LONGEST_ZONE
            }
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesInPlace {
    pub version: RulesVersion,
    pub name: String,
    /// Who set them.
    pub from: String,
    pub until: Option<i64>,
    pub then: Option<UsualRules>,
    pub paused: bool,
    /// Whether they apply right now. They may only be meant for certain times.
    pub on: bool,
    /// How many minutes the signed-in user has left today, if that is limited.
    pub minutes_left: Option<u32>,
}

impl RulesInPlace {
    /// These rules, and the ones that apply again after them.
    pub fn versions(&self) -> impl Iterator<Item = RulesVersion> + use<> {
        let usual = self.then.as_ref().map(|usual| usual.version);
        std::iter::once(self.version).chain(usual)
    }
}

/// The rules that apply again after others that were only meant for a while.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsualRules {
    pub version: RulesVersion,
    pub name: String,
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

    fn rules(set: RuleSet) -> Rules {
        let time_zone = "Europe/Berlin".into();
        Rules {
            library: PublicKey([5; 32]),
            edition: 1,
            set,
            time_zone,
            until: None,
            password: None,
        }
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
            let rules = Box::new(rules(RuleSet { limit: Some(limit), ..RuleSet::default() }));
            let both = [RulesCommand::Use(rules.clone()), RulesCommand::Update(rules)];
            both.map(|command| command.is_valid())
        };
        assert!(RulesCommand::Use(Box::new(rules(RuleSet::default()))).is_valid());
        assert_eq!((limit(15), limit(300)), ([true; 2], [true; 2]));
        assert_eq!((limit(14), limit(301)), ([false; 2], [false; 2]));
        assert!(RulesCommand::MoreTime(10).is_valid());
        assert!(!RulesCommand::MoreTime(0).is_valid());
        assert!(!RulesCommand::MoreTime(MOST_MINUTES + 1).is_valid());
    }

    #[test]
    fn rules_survive_the_trip() {
        let password = Some(HashedPassword::new("open sesame", [3; 16]).unwrap());
        let set =
            RuleSet { id: 7, name: "Exam".into(), block_internet: true, ..RuleSet::default() };
        let command = RulesCommand::Use(Box::new(Rules { until: Some(1), password, ..rules(set) }));
        let bytes = crate::encode(&command).unwrap();
        assert_eq!(crate::decode::<RulesCommand>(&bytes).unwrap(), command);
    }

    #[test]
    fn rules_are_known_by_their_console_and_number() {
        let version = rules(RuleSet { id: 7, ..RuleSet::default() }).version();
        assert!(version.is_same_set(&RulesVersion { edition: 2, ..version }));
        assert!(!version.is_same_set(&RulesVersion { id: 8, ..version }));
        assert!(!version.is_same_set(&RulesVersion { library: PublicKey([6; 32]), ..version }));
    }
}
