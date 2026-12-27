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

#[derive(Clone)]
struct FakePc(Arc<Mutex<World>>);

impl FakePc {
    fn new(monitors: &[MonitorInfo]) -> Self {
        Self(Arc::new(Mutex::new(World {
            now: Instant::now(),
            protected: false,
            monitors: monitors.to_vec(),
            shades: monitors.iter().map(|m| (m.name.clone(), 10)).collect(),
            events: Vec::new(),
            opened: Vec::new(),
            open_now: 0,
            can_open: true,
            can_refresh: true,
            breaks_early: false,
            prompt_during_copy: false,
            calls: 0,
        })))
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap()
    }

    fn after(&self, time: Duration, event: impl FnOnce(&mut World) + Send + 'static) {
        let mut world = self.world();
        let at = world.now + time;
        world.events.push((at, Box::new(event)));
    }

    fn engine(&self) -> Engine<Self> {
        Engine::new(self.clone())
    }

    /// Asks for a frame and returns it with the time that took on this PC.
    fn ask(&self, engine: &mut Engine<Self>, choice: MonitorChoice) -> (Grab, Duration) {
        let start = self.world().now;
        let grab = engine.next_frame(choice, SECOND).unwrap();
        (grab, self.world().now - start)
    }
}

impl Platform for FakePc {
    fn is_protected(&mut self) -> bool {
        let mut world = self.world();
        world.calls += 1;
        world.protected
    }

    fn monitors(&mut self) -> WindowsResult<Vec<MonitorInfo>> {
        Ok(self.world().monitors.clone())
    }

    fn open(&mut self, monitor: &MonitorInfo, failures: u32) -> WindowsResult<Box<dyn Capture>> {
        let mut world = self.world();
        let now = world.now;
        world.opened.push((now, failures));
        if !world.can_open {
            return Err(DXGI_ERROR_ACCESS_LOST.into());
        }
        world.open_now += 1;
        Ok(Box::new(FakeCapture { pc: self.clone(), monitor: monitor.clone(), shade: None }))
    }

    fn now(&self) -> Instant {
        self.world().now
    }

    fn sleep(&mut self, time: Duration) {
        self.world().pass(time);
    }
}

struct FakeCapture {
    pc: FakePc,
    monitor: MonitorInfo,
    shade: Option<u8>,
}

impl Drop for FakeCapture {
    fn drop(&mut self) {
        self.pc.world().open_now -= 1;
    }
}

impl Capture for FakeCapture {
    fn refresh(&mut self, wait: Duration) -> WindowsResult<bool> {
        let mut world = self.pc.world();
        let deadline = world.now + wait;
        loop {
            if !world.can_refresh || (world.breaks_early && self.shade.is_some()) {
                return Err(DXGI_ERROR_ACCESS_LOST.into());
            }
            let shade = world.shades.get(&self.monitor.name).copied();
            if shade != self.shade {
                self.shade = shade;
                return Ok(true);
            }
            if world.now >= deadline {
                return Ok(false);
            }
            world.pass(TICK);
        }
    }

    fn draw_picture(&self, target: &mut Frame, (left, top): (u32, u32)) -> WindowsResult<()> {
        let mut world = self.pc.world();
        if world.prompt_during_copy {
            world.protected = true;
        }
        let (width, height) = (self.monitor.width, self.monitor.height);
        let area = crate::frame::Area { x: left, y: top, width, height };
        let shade = self.shade.unwrap();
        target
            .paste(area, &Frame::filled(width, height, [shade, shade, shade, 255]).unwrap().pixels);
        Ok(())
    }

    /// Leaves one white pixel, just left of the monitor's top left corner.
    fn draw_pointer(&self, target: &mut Frame, (left, top): (u32, u32)) {
        if left > 0 {
            let at = (top * target.width + left - 1) as usize * 4;
            target.pixels[at..at + 4].copy_from_slice(&[255; 4]);
        }
    }

    fn path(&self) -> CapturePath {
        CapturePath::Duplication
    }
}
