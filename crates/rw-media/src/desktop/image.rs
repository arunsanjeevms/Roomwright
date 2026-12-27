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
