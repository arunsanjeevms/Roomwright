//! Sends recordings and events to places outside the room.
//!
//! Everything goes straight from this PC to the school's own account or server, and only
//! over encrypted connections. What is sent there, and when, is decided elsewhere.

mod azure;
mod dav;
mod ftps;
mod history;
#[cfg(test)]
mod history_tests;
mod hook;
mod postgres;
mod pretend;
mod pretend_history;
mod program;
mod s3;
mod scram;
mod sftp;
mod storage;
mod words;

pub use history::{Rights, SHARED_AT_ONCE, SharedAction, SharedHistory, SharedNote, SharedPc};
pub use hook::{Hook, new_secret};
pub use postgres::{DatabaseError, DatabaseSettings};
pub use pretend::{Heard, PretendServer};
pub use pretend_history::PretendDatabase;
pub use rw_win::web::{Web, WebError};
pub use sftp::{ServerKey, answer_if_asked, ask_for_key};
pub use storage::{
    Parcel, Problem, SendError, Storage, StorageKind, StorageSettings, Watch, open_storage,
};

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

/// A secret together with what it is for, as it is kept on the disk.
///
/// A password must never go to another server, only because somebody has changed the
/// address in the settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeptSecret {
    /// Such as [`StorageSettings::purpose`].
    pub purpose: String,
    pub secret: Secret,
}

impl KeptSecret {
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let purpose = self.purpose.as_bytes();
        let length = (purpose.len() as u32).to_le_bytes();
        Zeroizing::new([&length, purpose, self.secret.text().as_bytes()].concat())
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (length, rest) = bytes.split_first_chunk::<4>()?;
        let (purpose, secret) = rest.split_at_checked(u32::from_le_bytes(*length) as usize)?;
        let read = |bytes: &[u8]| std::str::from_utf8(bytes).ok().map(str::to_owned);
        Some(Self { purpose: read(purpose)?, secret: Secret(Zeroizing::new(read(secret)?)) })
    }

    /// The secret, if it is meant for this.
    pub fn for_purpose(&self, purpose: &str) -> Secret {
        if self.purpose == purpose { self.secret.clone() } else { Secret::default() }
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.is_empty() { "Secret(none)" } else { "Secret(…)" })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_kept_for_one_purpose() {
        let kept = KeptSecret { purpose: "S3\nhttps://é".into(), secret: Secret::new("pä$$") };
        let bytes = kept.to_bytes();
        assert_eq!(KeptSecret::from_bytes(&bytes).as_ref(), Some(&kept));
        assert_eq!(KeptSecret::from_bytes(&bytes[..9]), None);
        assert_eq!(KeptSecret::from_bytes(&[]), None);
        assert_eq!(kept.for_purpose("S3\nhttps://é").text(), "pä$$");
        assert!(kept.for_purpose("S3\nhttps://elsewhere").is_empty());
    }
}
