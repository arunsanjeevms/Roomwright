//! Just enough drawing for a synthetic desktop: rectangles and digits.

use crate::{BYTES_PER_PIXEL, Frame, frame};

pub(super) type Colour = [u8; 4];

const GLYPH_COLUMNS: u32 = 5;
const GLYPH_ROWS: u32 = 7;

/// The digits 0 to 9, one row per byte, leftmost column in bit 4.
const DIGITS: [[u8; GLYPH_ROWS as usize]; 10] = [
    [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
    [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
    [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
    [0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110],
    [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
    [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
    [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
    [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
    [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
    [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
];

pub(super) struct Painter<'a>(pub &'a mut Frame);

impl Painter<'_> {
    /// Fills a rectangle. Whatever falls outside the frame is left out.
    pub fn rect(&mut self, left: u32, top: u32, width: u32, height: u32, colour: Colour) {
        let right = left.saturating_add(width).min(self.0.width) as usize;
        let bottom = top.saturating_add(height).min(self.0.height);
        let left = left as usize;
        if left >= right {
            return;
        }
        let stride = self.0.stride();
        for row in top..bottom {
            let start = row as usize * stride;
            let span = start + left * BYTES_PER_PIXEL..start + right * BYTES_PER_PIXEL;
            frame::fill(&mut self.0.pixels[span], colour);
        }
    }

    /// Writes a number with its top left corner at the given place. Each font
    /// pixel becomes a square of `scale` pixels.
    pub fn number(&mut self, value: u64, left: u32, top: u32, scale: u32, colour: Colour) {
        for (position, digit) in value.to_string().bytes().enumerate() {
            let left = left + position as u32 * (GLYPH_COLUMNS + 1) * scale;
            self.glyph(DIGITS[usize::from(digit - b'0')], left, top, scale, colour);
        }
    }

    fn glyph(&mut self, rows: [u8; 7], left: u32, top: u32, scale: u32, colour: Colour) {
        for (y, bits) in (0..).zip(rows) {
            for x in (0..GLYPH_COLUMNS).filter(|x| bits & (0b10000 >> x) != 0) {
                self.rect(left + x * scale, top + y * scale, scale, scale, colour);
            }
        }
    }
}
