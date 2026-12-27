//! Shrinks frames to the size a viewer asked for.

use fast_image_resize::{
    FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
    images::{Image, ImageRef},
};

use crate::{Frame, MediaError, frame::byte_len};

/// The largest size with the same shape that fits the box.
///
/// Never larger than the original and never zero, whatever goes in.
pub fn fit_within(width: u32, height: u32, max_width: u32, max_height: u32) -> (u32, u32) {
    let [width, height, max_width, max_height] =
        [width, height, max_width, max_height].map(|side| u64::from(side.max(1)));
    let round_div = |a: u64, b: u64| (a + b / 2) / b;
    let (fitted_width, fitted_height) = if width <= max_width && height <= max_height {
        (width, height)
    } else if width * max_height >= height * max_width {
        (max_width, round_div(height * max_width, width))
    } else {
        (round_div(width * max_height, height), max_height)
    };
    // Both are at most the original size, which came from a u32.
    (fitted_width.max(1) as u32, fitted_height.max(1) as u32)
}

/// Shrinks frames, reusing its buffers from one to the next.
pub struct Scaler {
    resizer: Resizer,
    options: ResizeOptions,
    output: Frame,
}

impl Default for Scaler {
    fn default() -> Self {
        Self::new()
    }
}
