//! A made-up PC with its own clock, so that hours of trouble take milliseconds.

use std::sync::{Arc, Mutex, MutexGuard};

use rw_proto::ScreenState::{Protected, Unavailable};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_ACCESS_LOST;

use super::*;

const SECOND: Duration = Duration::from_secs(1);
const TICK: Duration = Duration::from_millis(1);

type Event = Box<dyn FnOnce(&mut World) + Send>;

struct World {
    now: Instant,
    protected: bool,
    monitors: Vec<MonitorInfo>,
    /// The shade each monitor shows. Changing it is what captures wait for.
    shades: HashMap<String, u8>,
    events: Vec<(Instant, Event)>,
    /// When each capture was started, and after how many failures.
    opened: Vec<(Instant, u32)>,
    open_now: usize,
    can_open: bool,
    can_refresh: bool,
    /// Whether every capture breaks after its first picture.
    breaks_early: bool,
    /// Opens a prompt just when the picture is being copied.
    prompt_during_copy: bool,
    calls: usize,
}

impl World {
    fn pass(&mut self, time: Duration) {
        self.now += time;
        while let Some(due) = self.events.iter().position(|(at, _)| *at <= self.now) {
            let (_, event) = self.events.remove(due);
            event(self);
        }
    }
}
