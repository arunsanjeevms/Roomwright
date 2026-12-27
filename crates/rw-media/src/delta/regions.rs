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

impl ChangeMap {
    fn between(old: &Frame, new: &Frame) -> Self {
        let columns = new.width.div_ceil(BLOCK);
        let stride = new.stride();
        let stripe = stride * BLOCK as usize;
        let mut changed = vec![false; (columns * new.height.div_ceil(BLOCK)) as usize];
        let stripes = old.pixels.chunks(stripe).zip(new.pixels.chunks(stripe));
        for ((old, new), changed) in stripes.zip(changed.chunks_mut(columns as usize)) {
            // Most of a desktop is still, so rule out as much as possible at once.
            if old != new {
                let lines = old.chunks_exact(stride).zip(new.chunks_exact(stride));
                for (old, new) in lines.filter(|(old, new)| old != new) {
                    mark_blocks(old, new, changed);
                }
            }
        }
        Self { columns, changed }
    }

    fn rows(&self) -> u32 {
        self.changed.len() as u32 / self.columns
    }

    fn is_changed(&self, column: u32, row: u32) -> bool {
        self.changed[(row * self.columns + column) as usize]
    }

    /// Covers every changed block. A box is cut in two for as long as leaving out
    /// the still part between saves more than another picture costs.
    fn boxes(&self) -> Vec<BlockBox> {
        let mut done = Vec::new();
        let whole = BlockBox { left: 0, top: 0, right: self.columns, bottom: self.rows() };
        let mut waiting = vec![whole];
        while let Some(area) = waiting.pop() {
            let columns = self.extents(area.columns(), area.rows(), |c, r| (c, r));
            let rows = self.extents(area.rows(), area.columns(), |r, c| (c, r));
            let (Some(across), Some(down)) = (span(&columns), span(&rows)) else {
                continue;
            };
            let tight = BlockBox {
                left: area.left + across.0,
                right: area.left + across.1,
                top: area.top + down.0,
                bottom: area.top + down.1,
            };
            let upright =
                best_cut(&columns).map(|(at, size)| (size, tight.cut_across(area.left + at)));
            let level = best_cut(&rows).map(|(at, size)| (size, tight.cut_down(area.top + at)));
            match upright.into_iter().chain(level).min_by_key(|(size, _)| *size) {
                Some((size, halves)) if size + CUT_COST < tight.size() => waiting.extend(halves),
                _ => done.push(tight),
            }
        }
        done
    }

    /// For each line along one direction, the span of changed blocks across it.
    fn extents(
        &self,
        along: std::ops::Range<u32>,
        across: std::ops::Range<u32>,
        place: impl Fn(u32, u32) -> (u32, u32),
    ) -> Vec<Option<Span>> {
        along
            .map(|line| {
                let hit = |other: &u32| {
                    let (column, row) = place(line, *other);
                    self.is_changed(column, row)
                };
                let first = across.clone().find(hit)?;
                let last = across.clone().rfind(hit)?;
                Some((first, last + 1))
            })
            .collect()
    }
}
