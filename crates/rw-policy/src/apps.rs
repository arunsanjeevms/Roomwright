//! Which programs a student may use.

use std::fmt;

use serde::{Deserialize, Serialize};

pub use crate::essential::TrustedDirs;
use crate::{essential, paths, wildcard};

/// How a list is used. Apps and websites share these modes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ListMode {
    /// Everything is allowed and the list is ignored.
    #[default]
    Open,
    /// Only what is on the list is blocked.
    BlockListed,
    /// Only what is on the list is allowed.
    OnlyListed,
    /// Nothing is allowed and the list is ignored.
    BlockAll,
}

impl ListMode {
    /// `find` returns the entry that matches, if there is one. It only runs when
    /// the answer depends on it.
    pub(crate) fn judge(self, find: impl FnOnce() -> Option<String>) -> Verdict {
        match self {
            ListMode::Open => Verdict::Allowed,
            ListMode::BlockListed => match find() {
                Some(entry) => Verdict::Blocked(BlockReason::Pattern(entry)),
                None => Verdict::Allowed,
            },
            ListMode::OnlyListed if find().is_some() => Verdict::Allowed,
            ListMode::OnlyListed | ListMode::BlockAll => Verdict::Blocked(BlockReason::Mode(self)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Allowed,
    Blocked(BlockReason),
}

impl Verdict {
    pub fn is_allowed(&self) -> bool {
        matches!(self, Verdict::Allowed)
    }
}

/// Why something is blocked, for the teacher's screen and the log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BlockReason {
    /// This entry in the list matched.
    Pattern(String),
    /// This keyword is in the page's title.
    Keyword(String),
    /// Nothing in the list allows it, or nothing is allowed at all.
    Mode(ListMode),
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PatternError {
    #[error("type the name of a program, such as game.exe")]
    Empty,
    #[error("this matches every program; to block them all, change the mode instead")]
    TooBroad,
    #[error("the name of a program can't contain {0:?}")]
    BadCharacter(char),
    #[error(r"start a folder with its drive, as in C:\Games, or with *\ for any drive")]
    NotAFullPath,
}

/// One entry in a list of apps.
///
/// - `game.exe`, or just `game`, is a program with that name in any folder.
/// - `game*.exe` uses `*` for any run of characters and `?` for exactly one.
/// - `C:\Games` or `C:\Games\*` is everything in that folder and the folders
///   inside it. `*\Games` is the same on any drive.
///
/// Capitals make no difference. In a list of the only apps allowed, prefer a
/// folder that students can't write to: a name alone also fits any program they
/// give that name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct AppPattern(String);
