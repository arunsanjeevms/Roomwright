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
