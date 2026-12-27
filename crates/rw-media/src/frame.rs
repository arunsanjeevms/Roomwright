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
