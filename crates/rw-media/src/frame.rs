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

    pub(crate) fn size(&self) -> (u32, u32) {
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
