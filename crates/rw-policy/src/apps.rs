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
