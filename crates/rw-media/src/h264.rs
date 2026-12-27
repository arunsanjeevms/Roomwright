//! H.264 through the software encoder and decoder that come with Windows.
//!
//! The graphics card's own encoder would be faster, but its results depend on the
//! make and driver. These are the same on every PC. Windows editions marked "N"
//! have neither, so ask `probe` before offering H.264.

mod decoder;
mod encoder;
mod nv12;
mod runtime;
mod transform;

pub use decoder::H264Decoder;
pub use encoder::{H264Encoder, H264Settings};

use std::sync::OnceLock;

/// What this PC can do with H.264.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct H264Support {
    pub encode: bool,
    pub decode: bool,
}

/// Finds out what this PC can do. The answer doesn't change while a program runs,
/// so only the first call takes time.
pub fn probe() -> H264Support {
    static SUPPORT: OnceLock<H264Support> = OnceLock::new();
    *SUPPORT.get_or_init(|| H264Support {
        encode: encoder::is_supported(),
        decode: decoder::is_supported(),
    })
}

/// The smallest side that Windows' encoder and decoder both accept.
const SMALLEST_SIDE: u32 = 64;

/// The size a picture has while it is encoded. Colours are stored for two by two
/// pixels at a time, so both sides have to be even.
fn coded_size((width, height): (u32, u32)) -> (u32, u32) {
    let side = |length: u32| length.max(SMALLEST_SIDE).next_multiple_of(2);
    (side(width), side(height))
}

#[cfg(test)]
mod tests;
