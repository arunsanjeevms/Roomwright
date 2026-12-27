use std::path::PathBuf;

use jiff::Timestamp;
use rw_link::Token;
use rw_proto::{PublicKey, Role};
use serde::{Deserialize, Serialize};

/// Where a desk stands on a room's plan, in desk-sized units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub x: f32,
    pub y: f32,
}

/// A PC that belongs to this console.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnownPc {
    pub key: PublicKey,
    /// What the PC calls itself.
    pub name: String,
    /// What the teacher calls it, if different.
    #[serde(default)]
    pub nickname: Option<String>,
    /// Where to reach it. Without one, the PC connects to us.
    #[serde(default)]
    pub address: Option<String>,
    /// Nested groups, outermost first.
    #[serde(default)]
    pub group: Vec<String>,
    #[serde(default)]
    pub place: Option<Place>,
}

impl KnownPc {
    pub fn label(&self) -> &str {
        self.nickname.as_deref().filter(|n| !n.trim().is_empty()).unwrap_or(&self.name)
    }
}

/// Lets PCs holding this token join until it expires.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Enrolment {
    pub role: Role,
    pub token: Token,
    pub expires: Timestamp,
}
