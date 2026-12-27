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

    fn draw_seed(&self, frame: &mut Frame) {
        let value = u64::from(self.seed);
        let (columns, rows) = number_size(value);
        let scale = (self.width * 3 / 5 / columns).min(self.height * 2 / 5 / rows).max(1);
        let left = self.width.saturating_sub(columns * scale) / 2;
        let top = self.height.saturating_sub(rows * scale) / 2;
        let shadow = (scale / 4).max(1);
        let mut painter = Painter(frame);
        painter.number(value, left + shadow, top + shadow, scale, [24, 24, 24, 255]);
        painter.number(value, left, top, scale, [255, 255, 255, 255]);
    }

    /// The step number sits where a clock would, so a live picture looks live.
    fn draw_taskbar(&self, frame: &mut Frame, step: u64) {
        let height = (self.height / 18).max(1);
        let top = self.height - height;
        let (columns, rows) = number_size(step);
        let scale = (height * 3 / 5 / rows).max(1);
        let left = self.width.saturating_sub(columns * scale + height / 2);
        let mut painter = Painter(frame);
        painter.rect(0, top, self.width, height, [48, 40, 36, 255]);
        painter.rect(
            height / 4,
            top + height / 4,
            height / 2,
            height / 2,
            hsv(self.hue(), 0.8, 1.0),
        );
        painter.number(step, left, top + height / 5, scale, [230, 230, 230, 255]);
    }

    fn is_protected(&self, step: u64) -> bool {
        self.protected.iter().any(|steps| steps.contains(&step))
    }

    fn monitor(&self) -> MonitorInfo {
        MonitorInfo {
            name: format!("Test pattern {}", self.seed),
            left: 0,
            top: 0,
            width: self.width,
            height: self.height,
            primary: true,
        }
    }
}

impl ScreenSource for TestPattern {
    fn monitors(&mut self) -> Result<Vec<MonitorInfo>, CaptureError> {
        Ok(vec![self.monitor()])
    }

    fn next_frame(
        &mut self,
        choice: MonitorChoice,
        timeout: Duration,
    ) -> Result<Grab, CaptureError> {
        if let MonitorChoice::Index(index @ 1..) = choice {
            return Err(CaptureError::NoSuchMonitor(index));
        }
        let deadline = Instant::now() + timeout;
        loop {
            let step = self.clock.step();
            let protected = self.is_protected(step);
            if protected {
                // The first picture afterwards is always sent, changed or not.
                self.seen.clear();
                if !std::mem::replace(&mut self.reported_protected, true) {
                    return Ok(Grab::Blocked(ScreenState::Protected));
                }
            } else {
                self.reported_protected = false;
                if self.seen.insert(choice, step) != Some(step) {
                    return Ok(Grab::Frame(self.frame_at(step)));
                }
            }
            if !self.clock.wait_for_next_step(deadline) {
                let blocked = Grab::Blocked(ScreenState::Protected);
                return Ok(if protected { blocked } else { Grab::Unchanged });
            }
        }
    }
}

struct Clock {
    base: u64,
    /// When the clock started and how long a step lasts, unless it is stopped.
    running: Option<(Instant, Duration)>,
}

impl Clock {
    fn step(&self) -> u64 {
        let elapsed = self.running.map_or(0, |(started, interval)| {
            (started.elapsed().as_nanos() / interval.as_nanos()) as u64
        });
        self.base + elapsed
    }

    /// Returns `false` if the deadline comes before the next step does.
    fn wait_for_next_step(&self, deadline: Instant) -> bool {
        let Some((started, interval)) = self.running else {
            return false;
        };
        let into_step = started.elapsed().as_nanos() % interval.as_nanos();
        let next = Instant::now() + interval - Duration::from_nanos(into_step as u64);
        thread::sleep(next.min(deadline).saturating_duration_since(Instant::now()));
        next <= deadline
    }
}

/// SplitMix64: small, and the same on every machine.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Part of a length, picked from a range of percentages.
    fn share(&mut self, length: u32, percent: Range<u64>) -> u32 {
        let picked = percent.start + self.next() % (percent.end - percent.start);
        ((u64::from(length) * picked / 100) as u32).max(1)
    }

    /// Something moving back and forth over `room` pixels.
    fn bounce(&mut self, room: u32, step: u64) -> u32 {
        let there_and_back = 2 * u64::from(room).max(1);
        let speed = (there_and_back / 160).max(1) * (1 + self.next() % 3);
        let start = self.next() % there_and_back;
        let travelled = (start + step % there_and_back * speed) % there_and_back;
        travelled.min(there_and_back - travelled).min(u64::from(room)) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Duration = Duration::ZERO;

    fn grab(pattern: &mut TestPattern) -> Grab {
        pattern.next_frame(MonitorChoice::Primary, NOW).unwrap()
    }

    fn is_frame(grab: &Grab) -> bool {
        matches!(grab, Grab::Frame(_))
    }

    #[test]
    fn the_same_seed_and_step_give_the_same_picture() {
        let a = TestPattern::new(7, 320, 180);
        let b = TestPattern::new(7, 320, 180);
        assert_eq!(a.frame_at(12), b.frame_at(12));
        assert_ne!(a.frame_at(12), a.frame_at(13));
        assert_ne!(a.frame_at(12), TestPattern::new(8, 320, 180).frame_at(12));
    }

    #[test]
    fn neighbouring_seeds_have_clearly_different_colours() {
        let corner = |seed| {
            let frame = TestPattern::new(seed, 64, 36).frame_at(0);
            [frame.pixels[0], frame.pixels[1], frame.pixels[2]].map(i32::from)
        };
        for seed in 0..40 {
            let (a, b) = (corner(seed), corner(seed + 1));
            let distance: i32 = a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum();
            assert!(distance > 60, "seeds {seed} and {} look alike: {a:?} {b:?}", seed + 1);
        }
    }

    #[test]
    fn nothing_changes_between_steps() {
        let mut pattern = TestPattern::new(1, 64, 36).paused();
        assert!(is_frame(&grab(&mut pattern)));
        assert_eq!(grab(&mut pattern), Grab::Unchanged);
        assert_eq!(grab(&mut pattern), Grab::Unchanged);
        pattern.advance(1);
        assert_eq!(grab(&mut pattern), Grab::Frame(pattern.frame_at(1)));
        assert_eq!(grab(&mut pattern), Grab::Unchanged);
    }

    #[test]
    fn each_choice_is_tracked_separately() {
        let mut pattern = TestPattern::new(1, 64, 36).paused();
        for choice in [MonitorChoice::Primary, MonitorChoice::All, MonitorChoice::Index(0)] {
            assert!(is_frame(&pattern.next_frame(choice, NOW).unwrap()));
            assert_eq!(pattern.next_frame(choice, NOW).unwrap(), Grab::Unchanged);
        }
        assert!(matches!(
            pattern.next_frame(MonitorChoice::Index(1), NOW),
            Err(CaptureError::NoSuchMonitor(1))
        ));
    }

    #[test]
    fn a_protected_period_blocks_the_picture_and_then_ends() {
        let mut pattern = TestPattern::new(1, 64, 36).paused().protected_during(1..3);
        assert!(is_frame(&grab(&mut pattern)));
        for _ in 1..3 {
            pattern.advance(1);
            assert_eq!(grab(&mut pattern), Grab::Blocked(ScreenState::Protected));
            assert_eq!(grab(&mut pattern), Grab::Blocked(ScreenState::Protected));
        }
        pattern.advance(1);
        assert_eq!(grab(&mut pattern), Grab::Frame(pattern.frame_at(3)));
    }

    #[test]
    fn a_running_clock_waits_for_the_next_step() {
        let interval = Duration::from_millis(40);
        let mut pattern = TestPattern::new(1, 16, 16).with_interval(interval);
        assert!(is_frame(&grab(&mut pattern)));
        let started = Instant::now();
        let next = pattern.next_frame(MonitorChoice::Primary, Duration::from_secs(5)).unwrap();
        assert!(is_frame(&next));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn odd_sizes_and_large_seeds_still_draw() {
        for (width, height) in [(0, 0), (1, 1), (1, 500), (500, 1), (7, 5), (33, 17)] {
            for seed in [0, 9, u32::MAX] {
                let frame = TestPattern::new(seed, width, height).frame_at(u64::MAX);
                assert!(frame.check().is_ok());
            }
        }
    }
}
