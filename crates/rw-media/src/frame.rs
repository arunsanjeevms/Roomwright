use std::{fmt, ops::Range};

use crate::MediaError;

/// Blue, green, red, alpha.
pub const BYTES_PER_PIXEL: usize = 4;

/// A picture as tightly packed BGRA rows, top row first.
///
/// Alpha has no meaning here. Every source sets it to 255, so a frame can be
/// shown as it is.
#[derive(Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Frame {
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, MediaError> {
        let frame = Self { width, height, pixels };
        frame.check()?;
        Ok(frame)
    }

    /// A frame of a single colour.
    pub fn filled(width: u32, height: u32, bgra: [u8; 4]) -> Result<Self, MediaError> {
        let bytes = byte_len(width, height).ok_or(MediaError::TooLarge { width, height })?;
        let mut pixels = vec![0; bytes];
        fill(&mut pixels, bgra);
        Self::new(width, height, pixels)
    }

    /// Takes a picture whose pixels are red, green, blue, alpha.
    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Self, MediaError> {
        let mut pixels = rgba.to_vec();
        pixels.chunks_exact_mut(4).for_each(|pixel| pixel.swap(0, 2));
        Self::new(width, height, pixels)
    }

    /// Copies the picture into `out` as red, green, blue, alpha, which is what
    /// windows are drawn with. `out` holds four bytes per pixel.
    pub fn write_rgba(&self, out: &mut [u8]) {
        for (from, to) in self.pixels.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
            to.copy_from_slice(&[from[2], from[1], from[0], 255]);
        }
    }

    /// Confirms the size and the pixels agree. The fields are public, so
    /// anything that indexes into `pixels` calls this first.
    pub(crate) fn check(&self) -> Result<(), MediaError> {
        let Self { width, height, ref pixels } = *self;
        if width == 0 || height == 0 || byte_len(width, height) != Some(pixels.len()) {
            return Err(MediaError::BadFrame { width, height, bytes: pixels.len() });
        }
        Ok(())
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub(crate) fn area(&self) -> Area {
        Area { x: 0, y: 0, width: self.width, height: self.height }
    }

    pub(crate) fn stride(&self) -> usize {
        self.width as usize * BYTES_PER_PIXEL
    }

    /// Replaces `out` with one part of the picture, tightly packed.
    pub(crate) fn copy_out(&self, area: Area, out: &mut Vec<u8>) {
        out.clear();
        for row in area.rows() {
            out.extend_from_slice(&self.pixels[area.bytes_in_row(row, self.stride())]);
        }
    }

    /// Overwrites one part of the picture with tightly packed pixels.
    pub(crate) fn paste(&mut self, area: Area, pixels: &[u8]) {
        let stride = self.stride();
        let source = pixels.chunks_exact(area.width as usize * BYTES_PER_PIXEL);
        for (row, line) in area.rows().zip(source) {
            self.pixels[area.bytes_in_row(row, stride)].copy_from_slice(line);
        }
    }
}

// Written by hand because the derived version prints the pixels, and what is on
// a student's screen must never end up in a log or a failed assertion.
impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Frame({}x{})", self.width, self.height)
    }
}

/// A rectangle inside a frame, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Area {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    pub fn pixels(self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    pub fn is_inside(self, width: u32, height: u32) -> bool {
        let fits = |start: u32, length: u32, limit: u32| {
            length > 0 && start.checked_add(length).is_some_and(|end| end <= limit)
        };
        fits(self.x, self.width, width) && fits(self.y, self.height, height)
    }

    fn rows(self) -> Range<u32> {
        self.y..self.y + self.height
    }

    fn bytes_in_row(self, row: u32, stride: usize) -> Range<usize> {
        let start = row as usize * stride + self.x as usize * BYTES_PER_PIXEL;
        start..start + self.width as usize * BYTES_PER_PIXEL
    }
}

/// Bytes in a tightly packed picture, or `None` if that overflows.
pub(crate) fn byte_len(width: u32, height: u32) -> Option<usize> {
    (width as usize).checked_mul(height as usize)?.checked_mul(BYTES_PER_PIXEL)
}

/// Repeats one pixel over the whole slice.
///
/// Doubling a copied prefix keeps this fast in unoptimised builds, where a loop
/// over millions of pixels is not.
pub(crate) fn fill(pixels: &mut [u8], bgra: [u8; 4]) {
    let Some(first) = pixels.first_chunk_mut() else {
        return;
    };
    *first = bgra;
    let mut done = BYTES_PER_PIXEL;
    while done < pixels.len() {
        let next = done.min(pixels.len() - done);
        pixels.copy_within(..next, done);
        done += next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_and_pixels_must_agree() {
        assert!(Frame::new(2, 3, vec![0; 24]).is_ok());
        assert!(Frame::new(2, 3, vec![0; 23]).is_err());
        assert!(Frame::new(2, 3, vec![0; 25]).is_err());
        assert!(Frame::new(0, 3, vec![]).is_err());
        assert!(Frame::new(3, 0, vec![]).is_err());
        assert!(Frame::new(u32::MAX, u32::MAX, vec![]).is_err());
    }

    #[test]
    fn impossible_sizes_fail_before_allocating() {
        assert!(matches!(
            Frame::filled(u32::MAX, u32::MAX, [0; 4]),
            Err(MediaError::TooLarge { .. })
        ));
    }

    #[test]
    fn debug_output_never_contains_pixels() {
        let frame = Frame::filled(2, 1, [201, 202, 203, 255]).unwrap();
        assert_eq!(format!("{frame:?}"), "Frame(2x1)");
    }

    #[test]
    fn fill_repeats_the_whole_pixel() {
        for count in [1, 2, 3, 5, 64, 100] {
            let frame = Frame::filled(count, 1, [1, 2, 3, 4]).unwrap();
            assert!(frame.pixels.chunks_exact(4).all(|p| p == [1, 2, 3, 4]));
        }
        fill(&mut [], [1, 2, 3, 4]);
    }

    #[test]
    fn colours_change_places_and_back() {
        let rgba = [1, 2, 3, 255, 4, 5, 6, 255];
        let frame = Frame::from_rgba(2, 1, &rgba).unwrap();
        assert_eq!(frame.pixels, [3, 2, 1, 255, 6, 5, 4, 255]);
        let mut back = [0; 8];
        frame.write_rgba(&mut back);
        assert_eq!(back, rgba);
        assert!(Frame::from_rgba(2, 2, &rgba).is_err());
    }

    #[test]
    fn a_part_can_be_copied_out_and_pasted_back() {
        let pixels: Vec<u8> = (0..4 * 3 * 4).collect();
        let source = Frame::new(4, 3, pixels).unwrap();
        let area = Area { x: 1, y: 1, width: 2, height: 2 };
        let mut part = Vec::new();
        source.copy_out(area, &mut part);
        assert_eq!(part, [20, 21, 22, 23, 24, 25, 26, 27, 36, 37, 38, 39, 40, 41, 42, 43]);

        let mut target = Frame::filled(4, 3, [0; 4]).unwrap();
        target.paste(area, &part);
        assert_eq!(target.pixels[20..28], source.pixels[20..28]);
        assert_eq!(target.pixels[36..44], source.pixels[36..44]);
        assert_eq!(target.pixels.iter().filter(|b| **b != 0).count(), 16);
    }

    #[test]
    fn areas_know_whether_they_fit() {
        let area = |x, y, width, height| Area { x, y, width, height };
        assert!(area(0, 0, 10, 10).is_inside(10, 10));
        assert!(area(9, 9, 1, 1).is_inside(10, 10));
        assert!(!area(1, 0, 10, 10).is_inside(10, 10));
        assert!(!area(0, 0, 0, 10).is_inside(10, 10));
        assert!(!area(u32::MAX, 0, 2, 1).is_inside(10, 10));
    }
}
