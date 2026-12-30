//! Seeing students through their own cameras.
//!
//! A teacher can only ask. The student PC opens its camera when the student agrees, and
//! at no other time, whatever a console sends. The answer to a request therefore only
//! says that the student was asked.

use serde::{Deserialize, Serialize};

use crate::{CameraId, StreamId};

/// How the pictures should be, if the student agrees.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameraOptions {
    pub id: CameraId,
    pub stream: StreamId,
    pub interval_ms: u32,
    /// The picture is scaled to fit inside this box and never enlarged.
    pub max_width: u16,
    pub max_height: u16,
    pub quality: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraCommand {
    /// Asks the student to switch the camera on.
    Ask(CameraOptions),
    /// The teacher no longer wants to see it.
    End(CameraId),
}

/// Why a student PC sends no pictures of its camera any more, or none at all.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraOff {
    /// The student didn't want to be seen, or no longer does.
    ByStudent,
    /// Their keyboard and mouse are locked, or a teacher uses them. Whether somebody is
    /// seen is up to them alone.
    NotFree,
    SignedOut,
    /// The PC couldn't go on.
    Broken(String),
}

/// What a student PC has to say about its camera.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraEvent {
    /// The student has switched it on.
    On(CameraId),
    Ended {
        camera: CameraId,
        why: CameraOff,
    },
    /// Why there are no pictures although it is on, or `None` once there are.
    Trouble {
        camera: CameraId,
        reason: Option<String>,
    },
}
