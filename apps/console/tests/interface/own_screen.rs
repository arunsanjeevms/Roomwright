//! The teacher's own screen, made up: two monitors on which nothing moves.

use std::{
    cell::RefCell,
    collections::HashSet,
    sync::{Arc, Mutex},
    time::Duration,
};

use roomwright_console::{own_screen::OwnScreen, ui::ShareStrip};
use rw_console::OpenScreen;
use rw_media::{CaptureError, Frame, Grab, ScreenSource, TestPattern, compare::difference};
use rw_proto::{InputEvent, MonitorChoice, MonitorInfo};
use slint::{PlatformError, Window};

/// What is on each monitor.
pub const SEEDS: [u32; 2] = [71, 72];
const SIZE: (u32, u32) = (1280, 720);

#[derive(Clone, Default)]
pub struct Seen {
    /// Windows that aren't in the picture, by their place in memory.
    pub kept_out: Arc<Mutex<HashSet<usize>>>,
    /// How many windows were out of the picture whenever a capture began.
    pub at_the_start: Arc<Mutex<Vec<usize>>>,
    /// What a student's mouse and keyboard did here.
    pub input: Arc<Mutex<Vec<(InputEvent, MonitorChoice)>>>,
}

pub struct MadeUpScreen {
    pub seen: Seen,
    /// Where the strip was put.
    pub strip_on: RefCell<Option<MonitorChoice>>,
}

fn monitor(number: usize) -> MonitorInfo {
    MonitorInfo {
        name: format!("Made-up monitor {}", number + 1),
        left: number as i32 * SIZE.0 as i32,
        top: 0,
        width: SIZE.0,
        height: SIZE.1,
        primary: number == 0,
    }
}

fn pattern(number: usize) -> TestPattern {
    TestPattern::new(SEEDS[number], SIZE.0, SIZE.1).paused()
}

/// Whether this is what one of the monitors shows.
pub fn is_monitor(number: usize, picture: &Frame) -> bool {
    let there = pattern(number).frame_at(0);
    difference(picture, &there).is_ok_and(|difference| difference.worst_block < 25.0)
}

struct Monitors([TestPattern; 2]);

impl ScreenSource for Monitors {
    fn monitors(&mut self) -> Result<Vec<MonitorInfo>, CaptureError> {
        Ok((0..SEEDS.len()).map(monitor).collect())
    }

    fn next_frame(
        &mut self,
        choice: MonitorChoice,
        timeout: Duration,
    ) -> Result<Grab, CaptureError> {
        let number = match choice {
            MonitorChoice::Index(index) => usize::from(index),
            MonitorChoice::Primary | MonitorChoice::All => 0,
        };
        self.0[number].next_frame(MonitorChoice::Primary, timeout)
    }
}

impl OwnScreen for MadeUpScreen {
    fn open(&self) -> OpenScreen {
        let seen = self.seen.clone();
        Arc::new(move || {
            let out = seen.kept_out.lock().unwrap().len();
            seen.at_the_start.lock().unwrap().push(out);
            Ok(Box::new(Monitors([pattern(0), pattern(1)])))
        })
    }

    fn monitors(&self) -> Vec<MonitorInfo> {
        (0..SEEDS.len()).map(monitor).collect()
    }

    fn keep_out(&self, window: &Window, out: bool) {
        let window = std::ptr::from_ref(window) as usize;
        let mut kept_out = self.seen.kept_out.lock().unwrap();
        if out {
            kept_out.insert(window);
        } else {
            kept_out.remove(&window);
        }
    }

    fn strip(&self) -> Result<ShareStrip, PlatformError> {
        ShareStrip::new()
    }

    fn place_strip(&self, _strip: &ShareStrip, choice: MonitorChoice) {
        *self.strip_on.borrow_mut() = Some(choice);
    }

    fn input(&self, event: InputEvent, choice: MonitorChoice) {
        self.seen.input.lock().unwrap().push((event, choice));
    }
}
