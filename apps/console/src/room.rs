//! What the board shows and how it reacts, worked out without any window.
//!
//! The windows only draw what this says, so selection, filtering, keyboard
//! movement and layout can all be tested directly.

use std::{
    cmp::Ordering,
    collections::{BTreeSet, HashMap, HashSet},
};

use jiff::{Timestamp, tz::TimeZone};
use rw_console::{ConsoleEvent, ConsoleSettings, KnownPc, LinkState, Place};
use rw_proto::{PublicKey, ScreenState, StudentStatus};
use slint::{Image, ModelRc, VecModel};

use crate::ui::{DeskState, DeskView, Direction, FactView, NeedView, SelectionView};

/// Someone who hasn't touched their PC for this long is worth a mention.
const IDLE_AFTER: u32 = 300;
/// New PCs line up in rows of this many until the teacher arranges them.
const DESKS_PER_ROW: usize = 6;
const GAP: f32 = 14.0;
const SMALLEST_TILE: f32 = 92.0;
const LARGEST_TILE: f32 = 480.0;
/// Below this width a tile shows no picture.
const PICTURE_FROM: f32 = 124.0;

/// The board's measurements, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Metrics {
    pub grid: bool,
    pub columns: usize,
    pub tile: f32,
    pub step_x: f32,
    pub step_y: f32,
    pub margin: f32,
    pub head: f32,
    pub width: f32,
    pub height: f32,
    pub scroll_x: f32,
    pub scroll_y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Area {
    fn overlaps(&self, other: &Area) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }
}

impl Metrics {
    /// Where a desk is drawn.
    fn area(&self, index: usize, place: Place) -> Area {
        let (column, row) = if self.grid {
            let columns = self.columns.max(1);
            ((index % columns) as f32, (index / columns) as f32)
        } else {
            (place.x, place.y)
        };
        let left = self.margin + column * self.step_x;
        let top = self.margin + self.head + row * self.step_y;
        Area { left, top, right: left + self.step_x - GAP, bottom: top + self.step_y - GAP }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// Show this group and the groups inside it.
    pub group: Option<Vec<String>>,
    pub search: String,
    pub only_connected: bool,
}
