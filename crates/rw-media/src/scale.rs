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

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::TestPattern;

    #[test]
    fn common_screens_fit_a_wall_tile() {
        assert_eq!(fit_within(1920, 1080, 320, 180), (320, 180));
        assert_eq!(fit_within(1366, 768, 320, 180), (320, 180));
        assert_eq!(fit_within(1080, 1920, 320, 180), (101, 180));
        assert_eq!(fit_within(5120, 1440, 320, 180), (320, 90));
        assert_eq!(fit_within(300, 100, 320, 180), (300, 100), "never enlarged");
    }

    #[test]
    fn extreme_shapes_never_reach_zero() {
        assert_eq!(fit_within(65_535, 1, 100, 100), (100, 1));
        assert_eq!(fit_within(1, u32::MAX, 100, 100), (1, 100));
        assert_eq!(fit_within(0, 0, 0, 0), (1, 1));
        assert_eq!(fit_within(1920, 1080, 0, 0), (1, 1));
    }

    #[test]
    fn a_frame_that_fits_is_not_copied() {
        let frame = TestPattern::new(1, 64, 36).frame_at(0);
        let mut scaler = Scaler::new();
        assert!(std::ptr::eq(scaler.fit(&frame, 64, 36).unwrap(), &frame));
    }

    #[test]
    fn flat_colour_survives_scaling_and_alpha_stays_opaque() {
        let frame = Frame::filled(200, 100, [10, 120, 240, 255]).unwrap();
        let mut scaler = Scaler::new();
        let small = scaler.fit(&frame, 77, 77).unwrap();
        assert_eq!(small.size(), (77, 39));
        assert!(small.pixels.chunks_exact(4).all(|p| p == [10, 120, 240, 255]));
    }

    #[test]
    fn alpha_stays_opaque_around_sharp_edges() {
        let frame = TestPattern::new(3, 640, 360).frame_at(5);
        let mut scaler = Scaler::new();
        let small = scaler.fit(&frame, 211, 211).unwrap();
        assert!(small.pixels.chunks_exact(4).all(|p| p[3] == 255));
    }

    #[test]
    fn buffers_are_reused_when_the_size_stays_the_same() {
        let pattern = TestPattern::new(1, 640, 360);
        let mut scaler = Scaler::new();
        let first = scaler.fit(&pattern.frame_at(0), 160, 90).unwrap().pixels.as_ptr();
        let second = scaler.fit(&pattern.frame_at(1), 160, 90).unwrap().pixels.as_ptr();
        assert_eq!(first, second);
    }

    #[test]
    fn a_frame_with_missing_pixels_is_refused() {
        let broken = Frame { width: 100, height: 100, pixels: vec![0; 10] };
        assert!(matches!(Scaler::new().fit(&broken, 10, 10), Err(MediaError::BadFrame { .. })));
    }

    /// Every size, weighted towards the small ones where rounding matters.
    fn side() -> impl Strategy<Value = u32> {
        prop_oneof![0u32..20, 1u32..5000, any::<u32>()]
    }

    proptest! {
        #[test]
        fn the_result_always_fits(w in side(), h in side(), mw in side(), mh in side()) {
            let (width, height) = fit_within(w, h, mw, mh);
            prop_assert!(width >= 1 && height >= 1);
            prop_assert!(width <= w.max(1) && height <= h.max(1), "enlarged");
            prop_assert!(width <= mw.max(1) && height <= mh.max(1), "left the box");
        }

        #[test]
        fn the_shape_is_kept(w in 1u32..100_000, h in 1u32..100_000, mw in side(), mh in side()) {
            let (width, height) = fit_within(w, h, mw, mh);
            // Each side is within a pixel of what the other side calls for.
            let scale = (f64::from(width) / f64::from(w), f64::from(height) / f64::from(h));
            let off = (f64::from(w) * scale.1 - f64::from(width)).abs()
                .min((f64::from(h) * scale.0 - f64::from(height)).abs());
            prop_assert!(off <= 1.0, "{w}x{h} became {width}x{height}");
        }

        #[test]
        fn nothing_is_shrunk_without_need(w in 1u32..5000, h in 1u32..5000) {
            prop_assert_eq!(fit_within(w, h, w, h), (w, h));
        }
    }
}
