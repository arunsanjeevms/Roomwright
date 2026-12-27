use bytes::Bytes;
use serde::{Deserialize, Serialize};

use crate::StreamId;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MonitorChoice {
    #[default]
    Primary,
    /// Every monitor, laid out as the student has them arranged.
    All,
    Index(u8),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub name: String,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Codec {
    /// Works everywhere. Sends only the regions that changed.
    Jpeg,
    /// Much smaller for moving pictures. Needs Media Foundation on both sides.
    H264,
}

/// Settings for the small live pictures on the seating plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallOptions {
    pub stream: StreamId,
    pub monitor: MonitorChoice,
    pub interval_ms: u32,
    /// The picture is scaled to fit inside this box and never enlarged.
    pub max_width: u16,
    pub max_height: u16,
    pub quality: u8,
}
