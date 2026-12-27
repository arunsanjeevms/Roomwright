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
