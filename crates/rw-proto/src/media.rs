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

/// Settings for one student's full view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewOptions {
    pub stream: StreamId,
    pub monitor: MonitorChoice,
    pub max_fps: u8,
    pub max_width: u16,
    pub max_height: u16,
    pub quality: u8,
    pub codec: Codec,
    /// The picture goes on to other students, and this one is told so.
    pub for_class: bool,
}

/// Settings for recording a screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordOptions {
    pub stream: StreamId,
    pub monitor: MonitorChoice,
    /// The shortest time from one picture to the next. While nothing changes, there is
    /// none at all.
    pub interval_ms: u32,
    /// The picture is scaled to fit inside this box and never enlarged.
    pub max_width: u16,
    pub max_height: u16,
    pub quality: u8,
    /// With JPEG, every picture is complete. A PC that can't make videos uses it as well.
    pub codec: Codec,
}

/// Why a picture is, or isn't, available.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ScreenState {
    #[default]
    Live,
    /// Windows is showing its sign-in or administrator prompt. Those screens are
    /// never captured.
    Protected,
    /// Nobody is signed in.
    NoUser,
    /// Capture failed and is being retried.
    Unavailable,
}

/// A changed region, encoded as its own JPEG.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Patch {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub jpeg: Bytes,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaPayload {
    /// A complete picture. It replaces whatever was shown before.
    Picture(Bytes),
    /// Changes to apply on top of the previous picture, in order.
    Patches(Vec<Patch>),
    H264 {
        key: bool,
        data: Bytes,
    },
    /// No picture, and the reason.
    State(ScreenState),
}

impl MediaPayload {
    /// How many bytes of picture there are.
    pub fn size(&self) -> usize {
        match self {
            Self::Picture(jpeg) => jpeg.len(),
            Self::Patches(patches) => patches.iter().map(|patch| patch.jpeg.len()).sum(),
            Self::H264 { data, .. } => data.len(),
            Self::State(_) => 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaPacket {
    pub stream: StreamId,
    /// Goes up by one per packet. A gap tells the receiver that changes were
    /// skipped and it must ask for a complete picture.
    pub sequence: u32,
    pub width: u16,
    pub height: u16,
    pub payload: MediaPayload,
}
