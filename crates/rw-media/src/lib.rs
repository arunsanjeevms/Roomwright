//! Screen capture, changed-tile JPEG, H.264 and voices.
//!
//! A `ScreenSource` produces `Frame`s. A `Scaler` shrinks them, an encoder turns
//! them into `rw_proto::MediaPayload`s, and a `Canvas` turns those back into a
//! frame on the other side.

mod adaptive;
pub mod camera;
pub mod compare;
pub mod delta;
mod desktop;
mod error;
mod foundation;
mod frame;
pub mod h264;
pub mod jpeg;
mod pattern;
pub mod scale;
mod source;
pub mod voice;

pub use adaptive::{AdaptiveEncoder, SETTLE_AFTER};
pub use delta::{Applied, Canvas, DeltaEncoder};
pub use desktop::{CapturePath, DesktopSource, monitors};
pub use error::{CaptureError, MediaError};
pub use frame::{BYTES_PER_PIXEL, Frame};
pub use h264::{H264Decoder, H264Encoder, H264Settings, H264Support};
pub use pattern::TestPattern;
pub use scale::{Scaler, fit_within};
pub use source::{Grab, ScreenSource};
