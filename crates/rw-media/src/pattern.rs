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

    /// Draws one step. The same step always gives the same picture.
    pub fn frame_at(&self, step: u64) -> Frame {
        let mut frame = Frame {
            width: self.width,
            height: self.height,
            pixels: vec![255; self.width as usize * self.height as usize * crate::BYTES_PER_PIXEL],
        };
        self.draw_background(&mut frame);
        for index in 0..WINDOWS {
            self.draw_window(&mut frame, index, step);
        }
        self.draw_seed(&mut frame);
        self.draw_taskbar(&mut frame, step);
        frame
    }

    /// Steps around the colour wheel by the golden angle, which keeps even
    /// neighbouring seeds far apart.
    fn hue(&self) -> f32 {
        (f64::from(self.seed) * 137.507_764 % 360.0) as f32
    }

    fn draw_background(&self, frame: &mut Frame) {
        let bands = self.height.min(48);
        let edge = |band| (u64::from(self.height) * u64::from(band) / u64::from(bands)) as u32;
        for band in 0..bands {
            let shade = 0.75 - 0.35 * band as f32 / bands as f32;
            let (top, bottom) = (edge(band), edge(band + 1));
            let colour = hsv(self.hue(), 0.55, shade);
            Painter(frame).rect(0, top, self.width, bottom - top, colour);
        }
    }

    fn draw_window(&self, frame: &mut Frame, index: u64, step: u64) {
        let mut random = Random(u64::from(self.seed) << 8 | index);
        let width = random.share(self.width, 24..40);
        let height = random.share(self.height, 24..40);
        let left = random.bounce(self.width - width, step);
        let top = random.bounce(self.height - height, step);
        let title = (height / 9).max(1);
        let accent = hsv((self.hue() + 60.0 * (index + 1) as f32) % 360.0, 0.6, 0.6);

        let mut painter = Painter(frame);
        painter.rect(left, top, width, height, [244, 244, 244, 255]);
        painter.rect(left, top, width, title, accent);
        for line in 0..6 {
            let length = random.share(width, 35..85);
            let y = top + title * 2 + line * title;
            painter.rect(left + width / 12, y, length, (title / 2).max(1), [92, 84, 80, 255]);
        }
    }
}
