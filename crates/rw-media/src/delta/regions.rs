//! Finds what changed between two frames, as few rectangles as make sense.

use crate::{
    Frame,
    frame::{Area, BYTES_PER_PIXEL},
};

/// Side of a compared block, in pixels. JPEG stores colour in 16-pixel squares,
/// so patches must start on a multiple of 16 to line up with a full picture.
const BLOCK: u32 = 32;

/// One more JPEG costs about 600 bytes of headers, as much as this many blocks of
/// an ordinary desktop. Cutting a rectangle in two has to save more than that.
const CUT_COST: u32 = 5;

/// The parts of `new` that differ from `old`. They never overlap. Both frames
/// must have the same size.
pub(super) fn changed_areas(old: &Frame, new: &Frame) -> Vec<Area> {
    ChangeMap::between(old, new).boxes().into_iter().map(|b| b.to_area(new)).collect()
}

/// Which blocks of the picture differ.
struct ChangeMap {
    columns: u32,
    changed: Vec<bool>,
}
