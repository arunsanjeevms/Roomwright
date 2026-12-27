//! Converts between BGRA and NV12, the format that video encoders work with.
//!
//! NV12 keeps brightness for every pixel, and below it colour for every two by two
//! pixels. The numbers are those of BT.709 with limited range, as used for HD
//! video.

use crate::{BYTES_PER_PIXEL, Frame, frame::byte_len};

/// Bytes in a picture of an even size.
pub fn size_of((width, height): (u32, u32)) -> usize {
    width as usize * height as usize * 3 / 2
}

/// Converts a frame to a picture of `width` x `height`, which are even and no
/// smaller than the frame. The last column and row are repeated to fill the rest,
/// because a hard edge there would cost the encoder many bytes.
pub fn from_frame(frame: &Frame, (width, height): (u32, u32), out: &mut [u8]) {
    let width = width as usize;
    let (brightness, colour) = out.split_at_mut(width * height as usize);
    let rows = frame.pixels.chunks_exact(frame.stride());
    let last = rows.clone().next_back().unwrap_or_default();
    let mut rows = rows.chain(std::iter::repeat(last));
    let pairs = brightness.chunks_exact_mut(2 * width).zip(colour.chunks_exact_mut(width));
    for ((brightness, colour), (upper, lower)) in
        pairs.zip(std::iter::from_fn(|| Some((rows.next()?, rows.next()?))))
    {
        let (first, second) = brightness.split_at_mut(width);
        brightness_row(upper, first);
        brightness_row(lower, second);
        colour_row(upper, lower, colour);
    }
}

fn brightness_row(pixels: &[u8], out: &mut [u8]) {
    let (pixels, _) = pixels.as_chunks::<BYTES_PER_PIXEL>();
    let (out, rest) = out.split_at_mut(pixels.len());
    for ([b, g, r, _], out) in pixels.iter().zip(&mut *out) {
        let sum = 47 * u16::from(*r) + 157 * u16::from(*g) + 16 * u16::from(*b);
        *out = ((sum + 16 * 256 + 128) >> 8) as u8;
    }
    rest.fill(out.last().copied().unwrap_or(16));
}
