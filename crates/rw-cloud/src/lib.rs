//! Sends recordings and events to places outside the room.
//!
//! Everything goes straight from this PC to the school's own account or server, and only
//! over encrypted connections. What is sent there, and when, is decided elsewhere.

mod azure;
mod dav;
mod hook;
mod pretend;
mod s3;
mod storage;
mod words;

pub use hook::{Hook, new_secret};
pub use pretend::{Heard, PretendServer};
pub use rw_win::web::{Web, WebError};
pub use storage::{Problem, SendError, Storage, StorageKind, StorageSettings, Watch, open_storage};

use zeroize::Zeroizing;

/// A password or key. It never shows up in logs, and is wiped when it's no longer needed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    pub fn new(text: impl Into<String>) -> Self {
        Self(Zeroizing::new(text.into()))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The secret itself, for the one place that it's meant for.
    pub fn text(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.is_empty() { "Secret(none)" } else { "Secret(…)" })
    }
}
