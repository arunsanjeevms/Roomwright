//! Programs no rule may block, because Windows, an accessibility need or
//! Roomwright itself depends on them.

use crate::{paths, wildcard};

/// Where this PC keeps Windows and Roomwright.
///
/// Essential programs only count as such in these places. Otherwise a student
/// could rename a game to `explorer.exe`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedDirs {
    windows: String,
    roomwright: String,
}

impl TrustedDirs {
    /// Takes the full paths of both folders, such as `C:\Windows` and
    /// `C:\Program Files\Roomwright`, or returns `None` if either isn't one.
    pub fn new(windows: &str, roomwright: &str) -> Option<Self> {
        let full = |path| Some(paths::tidy(path)).filter(|path| paths::is_full(path));
        Some(Self { windows: full(windows)?, roomwright: full(roomwright)? })
    }
}

const OUR_PROGRAMS: &str = "roomwright-*.exe";
