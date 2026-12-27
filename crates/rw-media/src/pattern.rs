//! A made-up desktop, for tests and simulated students.

mod paint;

use std::{
    collections::HashMap,
    ops::Range,
    thread,
    time::{Duration, Instant},
};

use rw_proto::{MonitorChoice, MonitorInfo, ScreenState};

use self::paint::{Painter, hsv, number_size};
use crate::{CaptureError, Frame, Grab, ScreenSource};

const WINDOWS: u64 = 3;
const DEFAULT_INTERVAL: Duration = Duration::from_millis(250);
const MAX_SIDE: u32 = 16_384;

/// An animated picture that depends only on its seed, size and step number.
///
/// The seed sets the colours and is written across the middle, so a wall of
/// simulated students is easy to tell apart.
pub struct TestPattern {
    seed: u32,
    width: u32,
    height: u32,
    clock: Clock,
    protected: Vec<Range<u64>>,
    /// The step last returned for each choice. Missing means a frame is due.
    seen: HashMap<MonitorChoice, u64>,
    reported_protected: bool,
}
