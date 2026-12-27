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

fn monitor(name: &str, (left, top): (i32, i32), (width, height): (u32, u32)) -> MonitorInfo {
    MonitorInfo { name: name.into(), left, top, width, height, primary: (left, top) == (0, 0) }
}

fn one_monitor() -> [MonitorInfo; 1] {
    [monitor("A", (0, 0), (8, 6))]
}

/// B stands to the left of the primary monitor and a little higher.
fn two_monitors() -> [MonitorInfo; 2] {
    [monitor("A", (0, 0), (8, 6)), monitor("B", (-4, -2), (4, 6))]
}

fn shade_at(frame: &Frame, x: u32, y: u32) -> [u8; 4] {
    let at = (y * frame.width + x) as usize * 4;
    frame.pixels[at..at + 4].try_into().unwrap()
}

#[track_caller]
fn frame(grab: Grab) -> Frame {
    let Grab::Frame(frame) = grab else { panic!("expected a frame, not {grab:?}") };
    frame
}

#[test]
fn a_frame_comes_at_once_and_then_only_after_a_change() {
    let pc = FakePc::new(&one_monitor());
    let mut engine = pc.engine();
    let (first, took) = pc.ask(&mut engine, MonitorChoice::Primary);
    assert_eq!((shade_at(&frame(first), 3, 3), took), ([10, 10, 10, 255], Duration::ZERO));
    assert_eq!(pc.ask(&mut engine, MonitorChoice::Primary), (Grab::Unchanged, SECOND));

    pc.after(SECOND * 3 / 5, |world| _ = world.shades.insert("A".into(), 20));
    let (next, took) = pc.ask(&mut engine, MonitorChoice::Primary);
    assert_eq!((shade_at(&frame(next), 3, 3), took), ([20, 20, 20, 255], SECOND * 3 / 5));
    assert_eq!(pc.world().opened.len(), 1);
}

#[test]
fn no_time_at_all_still_gives_what_is_ready() {
    let pc = FakePc::new(&one_monitor());
    let mut engine = pc.engine();
    frame(engine.next_frame(MonitorChoice::Primary, Duration::ZERO).unwrap());
    let start = pc.world().now;
    let again = engine.next_frame(MonitorChoice::Primary, Duration::ZERO).unwrap();
    assert_eq!((again, pc.world().now), (Grab::Unchanged, start));
}

#[test]
fn a_protected_screen_is_reported_at_once_and_then_waited_for() {
    let pc = FakePc::new(&one_monitor());
    let mut engine = pc.engine();
    frame(pc.ask(&mut engine, MonitorChoice::Primary).0);

    pc.world().protected = true;
    let blocked = || Grab::Blocked(Protected);
    assert_eq!(pc.ask(&mut engine, MonitorChoice::Primary), (blocked(), Duration::ZERO));
    assert_eq!(pc.world().open_now, 0, "nothing may be captured now");
    for _ in 0..3 {
        assert_eq!(pc.ask(&mut engine, MonitorChoice::Primary), (blocked(), SECOND));
    }
    assert_eq!(pc.world().opened.len(), 1, "nothing may be tried either");

    pc.after(Duration::from_millis(200), |world| world.protected = false);
    let (grab, took) = pc.ask(&mut engine, MonitorChoice::Primary);
    frame(grab);
    let closed = Duration::from_millis(200);
    assert!(took >= closed + SETTLE - BLOCKED_WAIT && took <= closed + SETTLE + BLOCKED_WAIT);
}

#[test]
fn a_frame_taken_while_a_prompt_opened_is_thrown_away() {
    let pc = FakePc::new(&one_monitor());
    let mut engine = pc.engine();
    pc.world().prompt_during_copy = true;
    let (grab, _) = pc.ask(&mut engine, MonitorChoice::Primary);
    assert_eq!(grab, Grab::Blocked(Protected));
    assert_eq!(pc.world().open_now, 0);
}

#[test]
fn a_prompt_that_opens_while_waiting_is_noticed_soon() {
    let pc = FakePc::new(&one_monitor());
    let mut engine = pc.engine();
    frame(pc.ask(&mut engine, MonitorChoice::Primary).0);
    pc.after(Duration::from_millis(300), |world| world.protected = true);
    let (grab, took) = pc.ask(&mut engine, MonitorChoice::Primary);
    assert_eq!(grab, Grab::Blocked(Protected));
    assert!(took <= Duration::from_millis(300) + LONGEST_WAIT);
}

#[test]
fn one_lost_capture_is_replaced_unnoticed() {
    let pc = FakePc::new(&one_monitor());
    let mut engine = pc.engine();
    frame(pc.ask(&mut engine, MonitorChoice::Primary).0);
    pc.world().can_refresh = false;
    pc.after(Duration::from_millis(20), |world| world.can_refresh = true);
    let (grab, took) = pc.ask(&mut engine, MonitorChoice::Primary);
    frame(grab);
    assert!(took < Duration::from_millis(200), "took {took:?}");
}

/// A broken driver must not turn the student's PC into a heater.
#[test]
fn a_screen_that_cannot_be_captured_is_tried_ever_more_rarely() {
    for breaks_at_once in [true, false] {
        let pc = FakePc::new(&one_monitor());
        let mut engine = pc.engine();
        pc.world().can_open = !breaks_at_once;
        pc.world().can_refresh = false;
        for _ in 0..30 {
            let (grab, took) = pc.ask(&mut engine, MonitorChoice::Primary);
            assert_eq!((grab, took), (Grab::Blocked(Unavailable), SECOND));
        }
        let world = pc.world();
        assert!((30..40).contains(&world.opened.len()), "{} attempts", world.opened.len());
        assert!(world.calls < 600, "{} looks in 30 seconds", world.calls);
        let failures: Vec<u32> = world.opened.iter().map(|(_, failures)| *failures).collect();
        assert_eq!(failures[..5], [0, 1, 2, 3, 4], "so that another way can be tried");
    }
}

#[test]
fn a_capture_that_keeps_breaking_after_one_picture_slows_down_too() {
    let pc = FakePc::new(&one_monitor());
    let mut engine = pc.engine();
    pc.world().breaks_early = true;
    let start = pc.world().now;
    while pc.world().now < start + 30 * SECOND {
        engine.next_frame(MonitorChoice::Primary, SECOND).unwrap();
    }
    let attempts = pc.world().opened.len();
    assert!((30..40).contains(&attempts), "{attempts} attempts");
}

#[test]
fn a_capture_that_lasted_is_a_fresh_start() {
    let pc = FakePc::new(&one_monitor());
    let mut engine = pc.engine();
    pc.world().can_open = false;
    pc.after(3 * SECOND, |world| world.can_open = true);
    for _ in 0..8 {
        pc.ask(&mut engine, MonitorChoice::Primary);
    }
    pc.world().opened.clear();
    pc.world().can_refresh = false;
    pc.after(TICK, |world| world.can_refresh = true);
    frame(pc.ask(&mut engine, MonitorChoice::Primary).0);
    assert_eq!(pc.world().opened[0].1, 1, "earlier failures are forgotten");
}

#[test]
fn a_capture_that_never_gives_a_picture_is_given_up() {
    let pc = FakePc::new(&one_monitor());
    let mut engine = pc.engine();
    pc.world().shades.clear();
    for _ in 0..4 {
        pc.ask(&mut engine, MonitorChoice::Primary);
    }
    assert!(pc.world().opened.len() >= 3);
}

#[test]
fn a_new_resolution_gives_a_new_size() {
    let pc = FakePc::new(&one_monitor());
    let mut engine = pc.engine();
    frame(pc.ask(&mut engine, MonitorChoice::Primary).0);
    pc.world().monitors[0].width = 5;
    let (grab, _) = pc.ask(&mut engine, MonitorChoice::Primary);
    assert_eq!(frame(grab).size(), (5, 6));
    assert_eq!(pc.world().open_now, 1);
}

#[test]
fn all_monitors_are_shown_as_they_are_arranged() {
    let pc = FakePc::new(&two_monitors());
    pc.world().shades.insert("B".into(), 90);
    let (grab, _) = pc.ask(&mut pc.engine(), MonitorChoice::All);
    let frame = frame(grab);
    assert_eq!(frame.size(), (12, 8));
    let (a, b) = ([10, 10, 10, 255], [90, 90, 90, 255]);
    for (x, y, expected) in [
        (0, 0, b),
        (3, 5, b),
        (4, 2, a),
        (11, 7, a),
        (0, 6, BLACK),
        (5, 0, BLACK),
        // A's pointer sticks out onto B, which is drawn after A.
        (3, 2, [255; 4]),
    ] {
        assert_eq!(shade_at(&frame, x, y), expected, "at {x},{y}");
    }
}

#[test]
fn a_change_on_any_monitor_is_noticed() {
    let pc = FakePc::new(&two_monitors());
    let mut engine = pc.engine();
    frame(pc.ask(&mut engine, MonitorChoice::All).0);
    assert_eq!(pc.ask(&mut engine, MonitorChoice::All), (Grab::Unchanged, SECOND));
    for (name, x, shade) in [("A", 11, 50), ("B", 0, 60)] {
        pc.after(SECOND / 2, move |world| _ = world.shades.insert(name.into(), shade));
        let (grab, took) = pc.ask(&mut engine, MonitorChoice::All);
        assert_eq!(shade_at(&frame(grab), x, 3), [shade, shade, shade, 255]);
        assert!(took <= SECOND / 2 + 2 * TURN, "noticed after {took:?}");
    }
}

#[test]
fn every_choice_is_followed_on_its_own() {
    let pc = FakePc::new(&two_monitors());
    let mut engine = pc.engine();
    let choices = [MonitorChoice::Primary, MonitorChoice::All, MonitorChoice::Index(1)];
    for choice in choices {
        frame(pc.ask(&mut engine, choice).0);
    }
    for shade in 20..25 {
        pc.world().shades.extend([("A".into(), shade), ("B".into(), shade + 100)]);
        let everything = choices.map(|choice| frame(pc.ask(&mut engine, choice).0));
        assert_eq!(shade_at(&everything[0], 0, 0)[0], shade);
        assert_eq!(shade_at(&everything[1], 0, 0)[0], shade + 100, "B went stale");
        assert_eq!(shade_at(&everything[2], 0, 0)[0], shade + 100);
    }
    for choice in choices {
        assert_eq!(pc.ask(&mut engine, choice).0, Grab::Unchanged);
    }
}

#[test]
fn a_monitor_can_be_unplugged_while_it_is_watched() {
    let pc = FakePc::new(&two_monitors());
    let mut engine = pc.engine();
    frame(pc.ask(&mut engine, MonitorChoice::Index(1)).0);
    frame(pc.ask(&mut engine, MonitorChoice::All).0);
    pc.world().monitors.pop();
    let missing = engine.next_frame(MonitorChoice::Index(1), SECOND);
    assert!(matches!(missing, Err(CaptureError::NoSuchMonitor(1))));
    assert_eq!(frame(pc.ask(&mut engine, MonitorChoice::All).0).size(), (8, 6));
}

#[test]
fn a_pc_without_any_monitor_is_unavailable_until_it_has_one() {
    let pc = FakePc::new(&[]);
    let mut engine = pc.engine();
    for choice in [MonitorChoice::Primary, MonitorChoice::All, MonitorChoice::Index(0)] {
        assert_eq!(pc.ask(&mut engine, choice), (Grab::Blocked(Unavailable), SECOND));
    }
    pc.world().shades.insert("A".into(), 1);
    pc.world().monitors.extend(one_monitor());
    assert!(frame(pc.ask(&mut engine, MonitorChoice::Primary).0).check().is_ok());
}

#[test]
fn captures_nobody_needs_are_closed() {
    let pc = FakePc::new(&two_monitors());
    let mut engine = pc.engine();
    frame(pc.ask(&mut engine, MonitorChoice::All).0);
    assert_eq!(pc.world().open_now, 2);
    for _ in 0..12 {
        pc.ask(&mut engine, MonitorChoice::Primary);
    }
    assert_eq!(pc.world().open_now, 1);
    frame(pc.ask(&mut engine, MonitorChoice::All).0);
    drop(engine);
    assert_eq!(pc.world().open_now, 0);
}

#[test]
fn pauses_grow_up_to_a_second() {
    let pauses = [0, 1, 2, 3, 4, 5, 6, 7, 8, u32::MAX].map(|n| back_off(n).as_millis());
    assert_eq!(pauses, [0, 0, 50, 100, 200, 400, 800, 1000, 1000, 1000]);
}
