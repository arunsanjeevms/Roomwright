//! Notes about how a PC is used, for reports.
//!
//! A PC keeps none unless an administrator turns that on, and it tells whoever sits
//! there. What was typed or clicked is never part of them, and neither is anything from
//! a private window.

use serde::{Deserialize, Serialize};

/// A year, and one day more if it has one.
pub const LONGEST_KEPT: u16 = 366;
/// So many notes at most come with one answer.
pub const NOTES_AT_ONCE: usize = 2_000;

/// How much is noted about websites.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum SiteDetail {
    #[default]
    Nothing,
    /// Only what they are called, such as "wikipedia.org".
    Names,
    /// Also the title of each page and its address up to the first "?" or "#". An
    /// enrolment file has to allow that.
    Pages,
}

/// What a PC notes. The default is nothing at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct UsageSettings {
    /// Who is signed in, and which programs are in front for how long.
    pub programs: bool,
    pub sites: SiteDetail,
    /// Every program that starts, and what it costs the PC.
    pub processes: bool,
    /// After so many days a note is deleted there.
    pub keep_days: u16,
}

impl Default for UsageSettings {
    fn default() -> Self {
        Self { programs: false, sites: SiteDetail::Nothing, processes: false, keep_days: 30 }
    }
}

impl UsageSettings {
    pub fn is_off(&self) -> bool {
        !self.needs_a_look() && !self.processes
    }

    /// Whether somebody has to look at what is in front of the student.
    pub fn needs_a_look(&self) -> bool {
        self.programs || self.sites != SiteDetail::Nothing
    }

    /// The same, but no more about websites than this.
    #[must_use]
    pub fn within(self, most: SiteDetail) -> Self {
        Self { sites: self.sites.min(most), ..self }
    }

    pub fn is_valid(&self) -> bool {
        (1..=LONGEST_KEPT).contains(&self.keep_days)
    }
}

/// What somebody did within a few minutes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageNote {
    /// The name of their Windows account.
    pub user: String,
    /// When it was seen first and last, in milliseconds since 1970.
    pub began: i64,
    pub ended: i64,
    pub used: Used,
}

/// Times are in milliseconds. Somebody is active as long as they touch the mouse or the
/// keyboard now and then.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Used {
    /// They were signed in.
    Pc {
        /// They had only just signed in.
        arrived: bool,
        active: u32,
    },
    /// This program was in front of all others.
    Program {
        /// What people call it.
        name: String,
        /// Its file, such as "winword.exe".
        file: String,
        front: u32,
        active: u32,
    },
    /// This website was in front of all others.
    Site { site: String, page: Option<PageSeen>, front: u32, active: u32 },
    /// Copies of this program ran, seen or unseen.
    Process {
        name: String,
        file: String,
        /// How many were started.
        started: u32,
        /// How long they kept the processor busy, on all cores together.
        processor: u32,
        /// The most memory they had, in bytes.
        memory: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PageSeen {
    /// Without anything after "?" or "#", which is often about a person.
    pub address: String,
    pub title: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UsageCommand {
    /// From now on the PC notes this much, whoever changed it before. It never notes
    /// more about websites than its enrolment allows.
    Configure(UsageSettings),
    /// Asks for the notes after this one. If they are from another log, all of them.
    Read { log: u64, after: u64 },
    /// Deletes every note on the PC. It goes on keeping new ones.
    Forget,
}

/// Some of a PC's notes, the oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsagePage {
    /// Changes when a PC begins with an empty log.
    pub log: u64,
    /// The number of the last one, for the next question.
    pub last: u64,
    pub notes: Vec<UsageNote>,
    pub has_more: bool,
}

/// How things stand with the notes of a PC. Every console is told.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageState {
    pub settings: UsageSettings,
    /// The most that may be noted about websites there.
    pub most: SiteDetail,
    /// Why nothing can be noted, as a sentence.
    pub problem: Option<String>,
}

/// The settings in a few words, for the action log.
pub(crate) fn in_words(settings: &UsageSettings) -> String {
    if settings.is_off() {
        return "nothing".to_owned();
    }
    let sites = match settings.sites {
        SiteDetail::Nothing => None,
        SiteDetail::Names => Some("names of websites"),
        SiteDetail::Pages => Some("web pages"),
    };
    let parts = [settings.programs.then_some("programs"), sites];
    let parts = parts.into_iter().chain([settings.processes.then_some("processes")]).flatten();
    let kept = match settings.keep_days {
        1 => "for 1 day".to_owned(),
        days => format!("for {days} days"),
    };
    format!("{}, {kept}", parts.collect::<Vec<_>>().join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_noted_unless_somebody_wants_it() {
        let usual = UsageSettings::default();
        assert!(usual.is_off() && usual.is_valid());
        assert_eq!(in_words(&usual), "nothing");
        let some = UsageSettings {
            programs: true,
            sites: SiteDetail::Names,
            processes: true,
            keep_days: 1,
        };
        assert!(!some.is_off());
        assert_eq!(in_words(&some), "programs, names of websites, processes, for 1 day");
        for keep_days in [0, LONGEST_KEPT + 1] {
            assert!(!UsageSettings { keep_days, ..some }.is_valid());
        }
    }

    #[test]
    fn page_addresses_are_the_most_there_is() {
        assert!(SiteDetail::Nothing < SiteDetail::Names && SiteDetail::Names < SiteDetail::Pages);
        let all = UsageSettings { sites: SiteDetail::Pages, ..UsageSettings::default() };
        assert_eq!(all.within(SiteDetail::Names).sites, SiteDetail::Names);
        assert_eq!(UsageSettings::default().within(SiteDetail::Pages), UsageSettings::default());
    }
}
