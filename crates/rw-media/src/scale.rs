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

impl Scaler {
    pub fn new() -> Self {
        // Catmull-Rom keeps small text sharper than bilinear for little more work.
        let filter = ResizeAlg::Convolution(FilterType::CatmullRom);
        Self {
            resizer: Resizer::new(),
            options: ResizeOptions::new().resize_alg(filter).use_alpha(false),
            output: Frame { width: 0, height: 0, pixels: Vec::new() },
        }
    }

    /// Shrinks `frame` to fit the box. One that already fits comes back as it is.
    pub fn fit<'a>(
        &'a mut self,
        frame: &'a Frame,
        max_width: u32,
        max_height: u32,
    ) -> Result<&'a Frame, MediaError> {
        frame.check()?;
        let (width, height) = fit_within(frame.width, frame.height, max_width, max_height);
        if (width, height) == frame.size() {
            return Ok(frame);
        }
        self.resize(frame, width, height)?;
        Ok(&self.output)
    }

    fn resize(&mut self, frame: &Frame, width: u32, height: u32) -> Result<(), MediaError> {
        let bytes = byte_len(width, height).ok_or(MediaError::TooLarge { width, height })?;
        self.output.pixels.resize(bytes, 0);
        (self.output.width, self.output.height) = (width, height);

        let failed = |error: &dyn std::error::Error| MediaError::Scale(error.to_string());
        let source = ImageRef::new(frame.width, frame.height, &frame.pixels, PixelType::U8x4)
            .map_err(|e| failed(&e))?;
        let mut target =
            Image::from_slice_u8(width, height, &mut self.output.pixels, PixelType::U8x4)
                .map_err(|e| failed(&e))?;
        self.resizer.resize(&source, &mut target, &self.options).map_err(|e| failed(&e))
    }
}
