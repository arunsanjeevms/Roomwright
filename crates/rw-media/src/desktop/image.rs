//! Draws a captured picture into a frame, upright.

use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_ROTATE180,
    DXGI_MODE_ROTATION_ROTATE270,
};

use crate::{BYTES_PER_PIXEL, Frame};

/// Small enough for both pictures' rows to stay in the CPU's cache.
const TILE: usize = 32;

/// How far a monitor is turned. Graphics cards hand out the picture the way the
/// panel was built, so that of a monitor on its side arrives lying down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    None,
    Quarter,
    Half,
    ThreeQuarters,
}

impl From<DXGI_MODE_ROTATION> for Turn {
    fn from(rotation: DXGI_MODE_ROTATION) -> Self {
        match rotation {
            DXGI_MODE_ROTATION_ROTATE90 => Self::Quarter,
            DXGI_MODE_ROTATION_ROTATE180 => Self::Half,
            DXGI_MODE_ROTATION_ROTATE270 => Self::ThreeQuarters,
            _ => Self::None,
        }
    }
}

impl Turn {
    /// Converts between the size on the desktop and the size as stored.
    pub fn swap_sides(self, (width, height): (u32, u32)) -> (u32, u32) {
        match self {
            Self::None | Self::Half => (width, height),
            Self::Quarter | Self::ThreeQuarters => (height, width),
        }
    }

    /// Where a pixel of the upright picture is found in the stored one.
    fn stored_at(self, (x, y): (usize, usize), (width, height): (usize, usize)) -> (usize, usize) {
        match self {
            Self::None => (x, y),
            Self::Quarter => (y, height - 1 - x),
            Self::Half => (width - 1 - x, height - 1 - y),
            Self::ThreeQuarters => (width - 1 - y, x),
        }
    }
}

/// A BGRA picture in memory that belongs to Windows. Its rows can be further
/// apart than they are long.
pub struct Image<'a> {
    pub pixels: &'a [u8],
    pub pitch: usize,
    pub width: u32,
    pub height: u32,
    pub turn: Turn,
}

impl Image<'_> {
    /// Draws the picture with its top left corner at `left`, `top`. It has to fit.
    pub fn draw(&self, target: &mut Frame, (left, top): (u32, u32)) {
        let stride = target.stride();
        let start = top as usize * stride + left as usize * BYTES_PER_PIXEL;
        let target = &mut target.pixels[start..];
        if self.turn == Turn::None {
            self.draw_rows(target, stride);
        } else {
            self.draw_turned(target, stride);
        }
    }

    fn draw_rows(&self, target: &mut [u8], stride: usize) {
        let length = self.width as usize * BYTES_PER_PIXEL;
        let rows = self.pixels.chunks(self.pitch).zip(target.chunks_mut(stride));
        for (from, to) in rows.take(self.height as usize) {
            let (from, _) = from[..length].as_chunks();
            let (to, _) = to[..length].as_chunks_mut();
            for (from, to) in from.iter().zip(to) {
                *to = opaque(*from);
            }
        }
    }

    /// Goes tile by tile. Walking whole columns of the stored picture would miss
    /// the CPU's cache on every pixel.
    fn draw_turned(&self, target: &mut [u8], stride: usize) {
        let stored = (self.width as usize, self.height as usize);
        let (width, height) = self.turn.swap_sides((self.width, self.height));
        let (width, height) = (width as usize, height as usize);
        for tile_y in (0..height).step_by(TILE) {
            for tile_x in (0..width).step_by(TILE) {
                for y in tile_y..height.min(tile_y + TILE) {
                    for x in tile_x..width.min(tile_x + TILE) {
                        let (from_x, from_y) = self.turn.stored_at((x, y), stored);
                        let from = pixel(self.pixels, self.pitch, from_x, from_y);
                        let at = y * stride + x * BYTES_PER_PIXEL;
                        target[at..at + BYTES_PER_PIXEL].copy_from_slice(&opaque(from));
                    }
                }
            }
        }
    }
}

fn pixel(pixels: &[u8], pitch: usize, x: usize, y: usize) -> [u8; 4] {
    let at = y * pitch + x * BYTES_PER_PIXEL;
    [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
}

/// Windows leaves the alpha of a screen undefined.
fn opaque(pixel: [u8; 4]) -> [u8; 4] {
    (u32::from_le_bytes(pixel) | 0xFF00_0000).to_le_bytes()
}
