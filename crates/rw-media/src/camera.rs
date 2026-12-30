//! Pictures of whoever sits in front of a PC.
//!
//! Nothing here decides whether somebody may be seen. A camera is open for exactly as
//! long as whoever opened it keeps it, and cameras show that with their light.

mod device;
mod made_up;
mod portrait;

pub use device::{DefaultCamera, has_camera};
pub use made_up::MadeUpCamera;
pub use portrait::{Portrait, PortraitCamera};

use crate::Frame;

/// Something that takes pictures. It stays on the thread that opened it.
pub trait Camera {
    /// Waits for the next picture. After an error it has to be opened again.
    fn picture(&mut self) -> Result<Frame, CameraError>;
}

/// Why there are no pictures. Teachers and students read this.
#[derive(Debug, thiserror::Error)]
pub enum CameraError {
    #[error("this PC has no camera")]
    NoCamera,
    #[error("Windows doesn't let programs use the camera there")]
    NotAllowed,
    #[error("another program is using the camera")]
    InUse,
    #[error("the camera was unplugged or switched off")]
    Gone,
    #[error("this edition of Windows can't use cameras")]
    Unavailable,
    #[error("the camera gave an unusable picture")]
    BadPicture,
    #[error("the camera doesn't work: {0}")]
    Windows(#[from] windows::core::Error),
}
