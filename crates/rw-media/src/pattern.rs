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

impl TestPattern {
    /// Sizes are clamped to between 1 and 16384 pixels.
    pub fn new(seed: u32, width: u32, height: u32) -> Self {
        Self {
            seed,
            width: width.clamp(1, MAX_SIDE),
            height: height.clamp(1, MAX_SIDE),
            clock: Clock { base: 0, running: Some((Instant::now(), DEFAULT_INTERVAL)) },
            protected: Vec::new(),
            seen: HashMap::new(),
            reported_protected: false,
        }
    }

    /// Sets the time between animation steps. The default is a quarter second.
    pub fn with_interval(mut self, interval: Duration) -> Self {
        self.clock.running = Some((Instant::now(), interval.max(Duration::from_millis(1))));
        self
    }

    /// Stops the clock, so only `advance` moves the animation on. Nothing waits
    /// while the clock is stopped, which keeps tests quick and repeatable.
    pub fn paused(mut self) -> Self {
        self.clock = Clock { base: self.clock.step(), running: None };
        self
    }

    /// Pretends a sign-in or administrator prompt is showing during these steps.
    pub fn protected_during(mut self, steps: Range<u64>) -> Self {
        self.protected.push(steps);
        self
    }

    pub fn advance(&mut self, steps: u64) {
        self.clock.base += steps;
    }

    /// The step the animation has reached.
    pub fn step(&self) -> u64 {
        self.clock.step()
    }
}
