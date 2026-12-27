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

fn colour_row(upper: &[u8], lower: &[u8], out: &mut [u8]) {
    let (upper, upper_rest) = upper.as_chunks::<{ 2 * BYTES_PER_PIXEL }>();
    let (lower, lower_rest) = lower.as_chunks::<{ 2 * BYTES_PER_PIXEL }>();
    let (out, _) = out.as_chunks_mut::<2>();
    let (whole, rest) = out.split_at_mut(upper.len());
    for ((upper, lower), out) in upper.iter().zip(lower).zip(&mut *whole) {
        *out = colour(upper, lower);
    }
    // An odd width leaves half a block, whose only column counts twice.
    let odd = |rest: &[u8]| rest.first_chunk::<4>().map(|&[b, g, r, a]| [b, g, r, a, b, g, r, a]);
    let edge = match (odd(upper_rest), odd(lower_rest)) {
        (Some(upper), Some(lower)) => colour(&upper, &lower),
        _ => whole.last().copied().unwrap_or([128; 2]),
    };
    rest.fill(edge);
}

fn colour(upper: &[u8; 8], lower: &[u8; 8]) -> [u8; 2] {
    let average = |channel: usize| {
        let sum = [upper[channel], upper[channel + 4], lower[channel], lower[channel + 4]];
        let [a, b, c, d] = sum.map(i16::from);
        (a + b + c + d + 2) >> 2
    };
    let (b, g, r) = (average(0), average(1), average(2));
    let cb = 112 * b - 86 * g - 26 * r;
    let cr = 112 * r - 102 * g - 10 * b;
    [cb, cr].map(|value| (((value + 128) >> 8) + 128) as u8)
}

/// Converts the top left part of a picture, whose rows are `pitch` pixels long and
/// which has `rows` of them. Returns `None` if `picture` is too short for that.
pub fn to_frame(
    picture: &[u8],
    (pitch, rows): (u32, u32),
    (width, height): (u32, u32),
) -> Option<Frame> {
    if picture.len() < size_of((pitch, rows)) || width > pitch || height > rows {
        return None;
    }
    let mut pixels = vec![0; byte_len(width, height)?];
    let (pitch, width_bytes) = (pitch as usize, width as usize * BYTES_PER_PIXEL);
    let (brightness, colour) = picture.split_at(pitch * rows as usize);
    for (y, out) in pixels.chunks_exact_mut(width_bytes).enumerate() {
        frame_row(&brightness[y * pitch..][..pitch], &colour[y / 2 * pitch..][..pitch], out);
    }
    Some(Frame { width, height, pixels })
}

fn frame_row(brightness: &[u8], colour: &[u8], out: &mut [u8]) {
    let (brightness, _) = brightness.as_chunks::<2>();
    let (colour, _) = colour.as_chunks::<2>();
    for ((brightness, colour), out) in brightness.iter().zip(colour).zip(out.chunks_mut(8)) {
        let [cb, cr] = colour.map(|value| i32::from(value) - 128);
        let shift = [541 * cb, -55 * cb - 136 * cr, 459 * cr];
        for (brightness, out) in brightness.iter().zip(out.chunks_exact_mut(4)) {
            let base = 298 * (i32::from(*brightness) - 16) + 128;
            let [b, g, r] = shift.map(|shift| ((base + shift) >> 8).clamp(0, 255) as u8);
            out.copy_from_slice(&[b, g, r, 255]);
        }
    }
}
