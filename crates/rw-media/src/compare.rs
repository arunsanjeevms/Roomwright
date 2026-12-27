//! Measures how alike two pictures look, for tests and diagnostics.

use crate::{BYTES_PER_PIXEL, Frame, MediaError};

const BLOCK: usize = 16;

/// Average difference per colour channel, from 0 (identical) to 255.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Difference {
    pub mean: f64,
    /// The same for the worst 16-pixel square. A misplaced patch hides in the
    /// mean but not here.
    pub worst_block: f64,
}

/// Compares two pictures of the same size, ignoring alpha.
pub fn difference(a: &Frame, b: &Frame) -> Result<Difference, MediaError> {
    a.check()?;
    b.check()?;
    if a.size() != b.size() {
        return Err(MediaError::WrongSize { expected: a.size(), found: b.size() });
    }
    let columns = (a.width as usize).div_ceil(BLOCK);
    let (mut total, mut worst) = (0u64, 0f64);
    let stripe = a.stride() * BLOCK;
    for (a_rows, b_rows) in a.pixels.chunks(stripe).zip(b.pixels.chunks(stripe)) {
        // Sum of differences and number of pixels for each block of the stripe.
        let mut blocks = vec![(0u64, 0u64); columns];
        for (a_row, b_row) in a_rows.chunks(a.stride()).zip(b_rows.chunks(a.stride())) {
            let width = BLOCK * BYTES_PER_PIXEL;
            for ((a, b), block) in a_row.chunks(width).zip(b_row.chunks(width)).zip(&mut blocks) {
                block.0 += colour_difference(a, b);
                block.1 += (a.len() / BYTES_PER_PIXEL) as u64;
            }
        }
        for (sum, pixels) in blocks {
            total += sum;
            worst = worst.max(sum as f64 / (pixels * 3) as f64);
        }
    }
    Ok(Difference { mean: total as f64 / (a.area().pixels() * 3) as f64, worst_block: worst })
}

fn colour_difference(a: &[u8], b: &[u8]) -> u64 {
    let pixels = a.chunks_exact(BYTES_PER_PIXEL).zip(b.chunks_exact(BYTES_PER_PIXEL));
    pixels
        .map(|(a, b)| (0..3).map(|channel| u64::from(a[channel].abs_diff(b[channel]))).sum::<u64>())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Area;

    #[test]
    fn identical_pictures_do_not_differ() {
        let frame = Frame::filled(33, 17, [1, 2, 3, 255]).unwrap();
        assert_eq!(difference(&frame, &frame).unwrap(), Difference { mean: 0.0, worst_block: 0.0 });
    }

    #[test]
    fn a_small_fault_shows_in_its_block_and_alpha_does_not_count() {
        let clean = Frame::filled(64, 64, [100, 100, 100, 255]).unwrap();
        let mut spoilt = clean.clone();
        spoilt.paste(Area { x: 32, y: 16, width: 16, height: 16 }, &[130, 130, 130, 0].repeat(256));
        let found = difference(&clean, &spoilt).unwrap();
        assert_eq!(found, Difference { mean: 30.0 / 16.0, worst_block: 30.0 });
    }

    #[test]
    fn different_sizes_cannot_be_compared() {
        let (a, b) = (Frame::filled(2, 3, [0; 4]).unwrap(), Frame::filled(3, 2, [0; 4]).unwrap());
        assert!(matches!(difference(&a, &b), Err(MediaError::WrongSize { .. })));
    }
}
