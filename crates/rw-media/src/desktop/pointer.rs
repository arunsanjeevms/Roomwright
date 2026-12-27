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
