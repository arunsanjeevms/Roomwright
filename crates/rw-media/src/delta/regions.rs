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

/// Start and end, not including the end.
type Span = (u32, u32);

/// From the first line with a change to the last.
fn span(lines: &[Option<Span>]) -> Option<Span> {
    let first = lines.iter().position(Option::is_some)?;
    let last = lines.iter().rposition(Option::is_some)?;
    Some((first as u32, last as u32 + 1))
}

/// Where to cut so that tight boxes around the two halves cover the least, and
/// how many blocks they then cover together.
fn best_cut(lines: &[Option<Span>]) -> Option<(u32, u32)> {
    let before = running_sizes(lines.iter());
    let after = running_sizes(lines.iter().rev());
    (1..lines.len())
        .map(|at| (at as u32, before[at] + after[lines.len() - at]))
        .min_by_key(|(_, size)| *size)
}

/// Entry `n` is the size of a tight box around the changes in the first `n` lines.
fn running_sizes<'a>(lines: impl Iterator<Item = &'a Option<Span>>) -> Vec<u32> {
    let mut sizes = vec![0];
    let mut first = None;
    let mut across: Option<Span> = None;
    let mut size = 0;
    for (index, line) in (0u32..).zip(lines) {
        if let Some((start, end)) = *line {
            let first = *first.get_or_insert(index);
            let (low, high) = across.map_or((start, end), |(a, b)| (a.min(start), b.max(end)));
            across = Some((low, high));
            size = (index + 1 - first) * (high - low);
        }
        sizes.push(size);
    }
    sizes
}

fn mark_blocks(old: &[u8], new: &[u8], changed: &mut [bool]) {
    let width = BLOCK as usize * BYTES_PER_PIXEL;
    for ((old, new), changed) in old.chunks(width).zip(new.chunks(width)).zip(changed) {
        *changed |= old != new;
    }
}

/// A rectangle of blocks. `right` and `bottom` are not included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BlockBox {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

impl BlockBox {
    fn columns(self) -> std::ops::Range<u32> {
        self.left..self.right
    }

    fn rows(self) -> std::ops::Range<u32> {
        self.top..self.bottom
    }

    fn size(self) -> u32 {
        (self.right - self.left) * (self.bottom - self.top)
    }

    fn cut_across(self, column: u32) -> [Self; 2] {
        [Self { right: column, ..self }, Self { left: column, ..self }]
    }

    fn cut_down(self, row: u32) -> [Self; 2] {
        [Self { bottom: row, ..self }, Self { top: row, ..self }]
    }

    /// Blocks along the right and bottom edges can hang over the picture.
    fn to_area(self, frame: &Frame) -> Area {
        let (x, y) = (self.left * BLOCK, self.top * BLOCK);
        Area {
            x,
            y,
            width: (self.right * BLOCK).min(frame.width) - x,
            height: (self.bottom * BLOCK).min(frame.height) - y,
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// Draws a map from text, where `#` is a changed block.
    fn map(rows: &[&str]) -> ChangeMap {
        ChangeMap {
            columns: rows[0].len() as u32,
            changed: rows.iter().flat_map(|row| row.bytes().map(|b| b == b'#')).collect(),
        }
    }

    fn boxes(rows: &[&str]) -> Vec<(u32, u32, u32, u32)> {
        let mut boxes: Vec<_> =
            map(rows).boxes().iter().map(|b| (b.left, b.top, b.right, b.bottom)).collect();
        boxes.sort_unstable();
        boxes
    }

    #[test]
    fn a_still_picture_has_no_changes() {
        assert_eq!(boxes(&["....", "...."]), []);
    }

    #[test]
    fn neighbours_become_one_rectangle() {
        assert_eq!(boxes(&["......", ".###..", ".###..", "......"]), [(1, 1, 4, 3)]);
        assert_eq!(boxes(&["##.##"]), [(0, 0, 5, 1)], "a small gap is cheaper to send");
    }

    #[test]
    fn distant_changes_stay_apart() {
        let corners = ["#..........", "...........", "..........#"];
        assert_eq!(boxes(&corners), [(0, 0, 1, 1), (10, 2, 11, 3)]);
    }

    #[test]
    fn a_moved_window_is_cut_where_it_saves_most() {
        let moved = [
            "########......",
            "########......",
            "########......",
            "......########",
            "......########",
            "......########",
        ];
        assert_eq!(boxes(&moved), [(0, 0, 8, 3), (6, 3, 14, 6)]);
    }

    #[test]
    fn a_change_is_found_in_every_corner_of_an_odd_size() {
        let old = Frame::filled(75, 70, [9; 4]).unwrap();
        for (x, y, expected) in [
            (0, 0, Area { x: 0, y: 0, width: 32, height: 32 }),
            (74, 0, Area { x: 64, y: 0, width: 11, height: 32 }),
            (0, 69, Area { x: 0, y: 64, width: 32, height: 6 }),
            (74, 69, Area { x: 64, y: 64, width: 11, height: 6 }),
        ] {
            let mut new = old.clone();
            new.paste(Area { x, y, width: 1, height: 1 }, &[200; 4]);
            assert_eq!(changed_areas(&old, &new), [expected]);
        }
    }

    proptest! {
        #[test]
        fn boxes_cover_every_change_once(
            columns in 1u32..24,
            changed in prop::collection::vec(prop::bool::weighted(0.2), 1..400),
        ) {
            let rows = (changed.len() as u32).div_ceil(columns);
            let mut map = ChangeMap { columns, changed };
            map.changed.resize((columns * rows) as usize, false);

            let mut covered = vec![0u8; map.changed.len()];
            let boxes = map.boxes();
            for area in &boxes {
                prop_assert!(area.right <= columns && area.bottom <= rows);
                for row in area.rows() {
                    for column in area.columns() {
                        covered[(row * columns + column) as usize] += 1;
                    }
                }
            }
            for (covered, changed) in covered.iter().zip(&map.changed) {
                prop_assert!(*covered <= 1, "two boxes overlap");
                prop_assert!(*covered == 1 || !changed, "a change was missed");
            }
            let size: u32 = boxes.iter().map(|b| b.size()).sum();
            prop_assert!(size + CUT_COST * boxes.len() as u32 <= columns * rows + CUT_COST);
        }
    }
}
