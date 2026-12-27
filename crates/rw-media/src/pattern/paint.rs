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

/// Size of a number in font pixels, without a gap after the last digit.
pub(super) fn number_size(value: u64) -> (u32, u32) {
    let digits = value.to_string().len() as u32;
    (digits * (GLYPH_COLUMNS + 1) - 1, GLYPH_ROWS)
}

/// A colour from its hue in degrees, with saturation and brightness from 0 to 1.
pub(super) fn hsv(hue: f32, saturation: f32, value: f32) -> Colour {
    let channel = |offset: f32| {
        let k = (offset + hue / 60.0) % 6.0;
        let level = value - value * saturation * k.min(4.0 - k).clamp(0.0, 1.0);
        (level * 255.0).round() as u8
    };
    [channel(1.0), channel(3.0), channel(5.0), 255]
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Colour = [255; 4];

    fn canvas(width: u32, height: u32) -> Frame {
        Frame::filled(width, height, [0, 0, 0, 255]).unwrap()
    }

    fn lit(frame: &Frame) -> usize {
        frame.pixels.chunks_exact(4).filter(|p| *p == WHITE).count()
    }

    #[test]
    fn rectangles_are_clipped() {
        let mut frame = canvas(10, 10);
        let mut painter = Painter(&mut frame);
        painter.rect(8, 8, 5, 5, WHITE);
        painter.rect(20, 0, 5, 5, WHITE);
        painter.rect(0, 20, 5, 5, WHITE);
        painter.rect(u32::MAX, u32::MAX, u32::MAX, u32::MAX, WHITE);
        assert_eq!(lit(&frame), 4);
    }

    #[test]
    fn digits_are_scaled_and_spaced() {
        let mut small = canvas(40, 20);
        Painter(&mut small).number(17, 0, 0, 1, WHITE);
        let mut large = canvas(40, 20);
        Painter(&mut large).number(17, 0, 0, 2, WHITE);
        assert_eq!(lit(&large), lit(&small) * 4);
        assert_eq!(number_size(17), (11, 7));
        assert_eq!(number_size(0), (5, 7));
    }

    #[test]
    fn hues_land_on_the_right_channels() {
        assert_eq!(hsv(0.0, 1.0, 1.0), [0, 0, 255, 255], "red");
        assert_eq!(hsv(120.0, 1.0, 1.0), [0, 255, 0, 255], "green");
        assert_eq!(hsv(240.0, 1.0, 1.0), [255, 0, 0, 255], "blue");
        assert_eq!(hsv(77.0, 0.0, 1.0), [255, 255, 255, 255], "white");
    }
}
