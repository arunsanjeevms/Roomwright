//! The mouse pointer, which Windows hands out separately from the picture.

use windows::Win32::Graphics::Dxgi::{
    DXGI_OUTDUPL_POINTER_SHAPE_INFO, DXGI_OUTDUPL_POINTER_SHAPE_TYPE,
    DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR, DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR,
    DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME,
};

use crate::{BYTES_PER_PIXEL, Frame};

/// What the pointer looks like.
pub struct Shape {
    width: usize,
    height: usize,
    pixels: Vec<[u8; BYTES_PER_PIXEL]>,
    /// The text cursor and others invert what is under them. For those, alpha is
    /// 255 where the picture shows through, and the colour is XORed onto it.
    inverts: bool,
}

impl Shape {
    /// Reads a shape as Windows stores it, or `None` if its sizes don't add up.
    pub fn read(info: &DXGI_OUTDUPL_POINTER_SHAPE_INFO, data: &[u8]) -> Option<Self> {
        let [width, height, pitch] = [info.Width, info.Height, info.Pitch].map(|n| n as usize);
        if pitch == 0 {
            return None;
        }
        let rows = Rows { data, pitch };
        match DXGI_OUTDUPL_POINTER_SHAPE_TYPE(info.Type as i32) {
            DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME => rows.monochrome(width, height / 2),
            DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR => rows.colour(width, height, false),
            DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR => rows.colour(width, height, true),
            _ => None,
        }
    }

    /// Draws the pointer with its top left corner at `left`, `top`. Parts that
    /// stick out are left off.
    pub fn draw(&self, target: &mut Frame, (left, top): (i32, i32)) {
        let stride = target.stride();
        let rows = visible(top, self.height, target.height);
        let columns = visible(left, self.width, target.width);
        for (from_y, to_y) in rows {
            let row = &mut target.pixels[to_y * stride..][..stride];
            for (from_x, to_x) in columns.clone() {
                let over = self.pixels[from_y * self.width + from_x];
                let under = &mut row[to_x * BYTES_PER_PIXEL..][..3];
                if self.inverts { invert(under, over) } else { blend(under, over) }
            }
        }
    }
}

/// Pairs each place along a shape's side with one in the picture, where there is
/// one.
fn visible(
    start: i32,
    length: usize,
    limit: u32,
) -> impl Iterator<Item = (usize, usize)> + Clone + use<> {
    (0..length).filter_map(move |from| {
        let to = i64::from(start) + from as i64;
        (0..i64::from(limit)).contains(&to).then_some((from, to as usize))
    })
}

fn blend(under: &mut [u8], [over @ .., alpha]: [u8; 4]) {
    let alpha = u32::from(alpha);
    for (under, over) in under.iter_mut().zip(over) {
        let mixed = u32::from(over) * alpha + u32::from(*under) * (255 - alpha);
        *under = ((mixed + 127) / 255) as u8;
    }
}

fn invert(under: &mut [u8], [over @ .., keep]: [u8; 4]) {
    for (under, over) in under.iter_mut().zip(over) {
        *under = (*under & keep) ^ over;
    }
}

struct Rows<'a> {
    data: &'a [u8],
    pitch: usize,
}

impl Rows<'_> {
    fn row(&self, y: usize, length: usize) -> Option<&[u8]> {
        self.data.get(y.checked_mul(self.pitch)?..)?.get(..length)
    }

    fn colour(&self, width: usize, height: usize, inverts: bool) -> Option<Shape> {
        let mut pixels = Vec::new();
        for y in 0..height {
            let row = self.row(y, width.checked_mul(BYTES_PER_PIXEL)?)?;
            pixels.extend_from_slice(row.as_chunks().0);
        }
        Some(Shape { width, height, pixels, inverts })
    }

    /// Two pictures of one bit per pixel, one above the other. The first says
    /// what to keep of the screen, the second what to invert after that.
    fn monochrome(&self, width: usize, height: usize) -> Option<Shape> {
        let mut pixels = Vec::new();
        for y in 0..height {
            let keep = self.row(y, width.div_ceil(8))?;
            let flip = self.row(height + y, width.div_ceil(8))?;
            pixels.extend((0..width).map(|x| {
                let flip = bit(flip, x);
                [flip, flip, flip, bit(keep, x)]
            }));
        }
        Some(Shape { width, height, pixels, inverts: true })
    }
}

/// One bit of a row, the leftmost pixel being the highest bit, as 0 or 255.
fn bit(row: &[u8], x: usize) -> u8 {
    if row[x / 8] & (0x80 >> (x % 8)) == 0 { 0 } else { 255 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GREY: [u8; 4] = [100, 150, 200, 255];

    fn info(
        kind: DXGI_OUTDUPL_POINTER_SHAPE_TYPE,
        width: u32,
        height: u32,
        pitch: u32,
    ) -> DXGI_OUTDUPL_POINTER_SHAPE_INFO {
        DXGI_OUTDUPL_POINTER_SHAPE_INFO {
            Type: kind.0 as u32,
            Width: width,
            Height: height,
            Pitch: pitch,
            ..Default::default()
        }
    }

    /// Draws a one-row shape at the left edge of a grey picture.
    fn drawn(shape: &Shape) -> Vec<[u8; 4]> {
        let mut frame = Frame::filled(4, 1, GREY).unwrap();
        shape.draw(&mut frame, (0, 0));
        frame.pixels.as_chunks().0.to_vec()
    }

    #[test]
    fn a_colour_pointer_is_blended_by_its_alpha() {
        let data = [0, 0, 0, 0, 0, 0, 0, 255, 200, 250, 100, 128, 9, 9, 9, 9];
        let info = info(DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR, 3, 1, 16);
        let shape = Shape::read(&info, &data).unwrap();
        assert_eq!(drawn(&shape), [GREY, [0, 0, 0, 255], [150, 200, 150, 255], GREY]);
    }

    #[test]
    fn a_masked_pointer_replaces_or_inverts() {
        let data = [1, 2, 3, 0, 255, 255, 255, 255, 0, 0, 0, 255];
        let info = info(DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR, 3, 1, 12);
        let shape = Shape::read(&info, &data).unwrap();
        assert_eq!(drawn(&shape), [[1, 2, 3, 255], [155, 105, 55, 255], GREY, GREY]);
    }

    #[test]
    fn a_monochrome_pointer_knows_four_effects() {
        // Keep then flip: black, white, untouched, inverted.
        let data = [0b0011_0000, 0, 0b0101_0000, 0];
        let info = info(DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME, 4, 2, 2);
        let shape = Shape::read(&info, &data).unwrap();
        assert_eq!(drawn(&shape), [[0, 0, 0, 255], [255; 4], GREY, [155, 105, 55, 255]]);
    }

    #[test]
    fn a_pointer_may_stick_out_on_every_side() {
        let shape = Shape { width: 3, height: 3, pixels: vec![[1, 1, 1, 255]; 9], inverts: false };
        for (at, covered) in [
            ((-1, -1), 4),
            ((0, 0), 9),
            ((3, 3), 4),
            ((4, 0), 3),
            ((-3, 0), 0),
            ((5, 5), 0),
            ((i32::MIN, i32::MAX), 0),
            ((i32::MAX, i32::MIN), 0),
        ] {
            let mut frame = Frame::filled(5, 5, GREY).unwrap();
            shape.draw(&mut frame, at);
            let changed = frame.pixels.chunks_exact(4).filter(|p| p[0] == 1).count();
            assert_eq!(changed, covered, "at {at:?}");
        }
    }

    #[test]
    fn shapes_that_do_not_add_up_are_refused() {
        let colour = DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR;
        let monochrome = DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME;
        let data = [0; 64];
        assert!(Shape::read(&info(colour, 4, 4, 16), &data).is_some());
        assert!(Shape::read(&info(colour, 4, 5, 16), &data).is_none());
        assert!(Shape::read(&info(colour, u32::MAX, u32::MAX, u32::MAX), &data).is_none());
        assert!(Shape::read(&info(monochrome, 32, 32, 4), &data).is_none());
        assert!(Shape::read(&info(monochrome, u32::MAX, 2, 0), &data).is_none());
        assert!(Shape::read(&info(DXGI_OUTDUPL_POINTER_SHAPE_TYPE(3), 1, 1, 4), &data).is_none());
    }
}
