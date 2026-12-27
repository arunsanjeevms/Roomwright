//! The decisions behind `DesktopSource`, kept apart from Windows itself. That way
//! a locked screen, a lost capture or an unplugged monitor can be tested without
//! causing one.

use std::{
    collections::HashMap,
    ops::Range,
    time::{Duration, Instant},
};

use rw_proto::{MonitorChoice, MonitorInfo, ScreenState};
use windows::{
    Win32::{
        Foundation::E_OUTOFMEMORY,
        Graphics::Dxgi::{DXGI_ERROR_NOT_FOUND, DXGI_ERROR_WAIT_TIMEOUT},
    },
    core::{Error, Result as WindowsResult},
};

use super::CapturePath;
use crate::{
    CaptureError, Frame, Grab,
    frame::{byte_len, fill},
};

/// The longest wait before looking for a prompt or a new monitor again.
const LONGEST_WAIT: Duration = Duration::from_millis(250);
/// How often to look whether a blocked screen has come back.
const BLOCKED_WAIT: Duration = Duration::from_millis(100);
/// How long to wait for one of several monitors before asking the next.
const TURN: Duration = Duration::from_millis(10);
/// A closing prompt fades out, so traces of it can outlast its window.
const SETTLE: Duration = Duration::from_millis(500);
/// A capture that has given no picture by now won't give one.
const FIRST_PICTURE: Duration = Duration::from_secs(1);
/// After this long, a capture that breaks counts as a new problem.
const STEADY: Duration = Duration::from_secs(2);
/// Shorter failures, such as a change of resolution, are kept from the caller.
const TOLERANCE: Duration = Duration::from_secs(1);
/// Captures nobody has asked for in this time are closed.
const IDLE: Duration = Duration::from_secs(10);

const BLACK: [u8; 4] = [0, 0, 0, 255];

/// What the engine needs from Windows.
pub trait Platform: Send {
    /// Whether a sign-in or administrator prompt may be on screen.
    fn is_protected(&mut self) -> bool;

    fn monitors(&mut self) -> WindowsResult<Vec<MonitorInfo>>;

    /// Starts capturing a monitor. `failures` counts the attempts in a row that
    /// didn't last.
    fn open(&mut self, monitor: &MonitorInfo, failures: u32) -> WindowsResult<Box<dyn Capture>>;

    fn now(&self) -> Instant;

    fn sleep(&mut self, time: Duration);
}

/// One monitor being captured. After any error, it has to be opened again.
pub trait Capture: Send {
    /// Waits for the picture or the pointer to change, and keeps a copy. Returns
    /// whether it did. There is a complete picture from the first `true` on.
    fn refresh(&mut self, wait: Duration) -> WindowsResult<bool>;

    /// Draws the picture with its top left corner at `at`. It fits.
    fn draw_picture(&self, target: &mut Frame, at: (u32, u32)) -> WindowsResult<()>;

    /// Draws the pointer, if it is on this monitor, whose corner is at `at`.
    fn draw_pointer(&self, target: &mut Frame, at: (u32, u32));

    fn path(&self) -> CapturePath;
}

struct Screen {
    info: MonitorInfo,
    open: Option<Open>,
}

struct Open {
    capture: Box<dyn Capture>,
    since: Instant,
    used: Instant,
    /// The value of `Engine::changes` when the picture last changed, or 0 before
    /// the first one.
    changed: u64,
}

pub struct Engine<P> {
    platform: P,
    screens: Vec<Screen>,
    /// Counts the changes on all screens together.
    changes: u64,
    /// The value of `changes` when a frame was last returned for each choice.
    seen: HashMap<MonitorChoice, u64>,
    failures: u32,
    retry_at: Instant,
    failing_since: Option<Instant>,
    protected_until: Option<Instant>,
    /// Whether the caller already knows that the screen is protected.
    told_protected: bool,
    path: Option<CapturePath>,
}

/// What keeps a look at the screen from giving a frame.
enum Setback {
    /// The capture broke. It is worth trying again.
    Lost(Error),
    /// The caller asked for something that doesn't exist.
    Refused(CaptureError),
}

impl From<Error> for Setback {
    fn from(error: Error) -> Self {
        Self::Lost(error)
    }
}

impl<P: Platform> Engine<P> {
    pub fn new(platform: P) -> Self {
        let now = platform.now();
        Self {
            platform,
            screens: Vec::new(),
            changes: 0,
            seen: HashMap::new(),
            failures: 0,
            retry_at: now,
            failing_since: None,
            protected_until: None,
            told_protected: false,
            path: None,
        }
    }

    /// How the last frame was captured.
    pub fn path(&self) -> Option<CapturePath> {
        self.path
    }

    pub fn is_blocked(&mut self) -> bool {
        self.platform.is_protected()
    }

    pub fn monitors(&mut self) -> Result<Vec<MonitorInfo>, CaptureError> {
        self.platform.monitors().map_err(CaptureError::Monitors)
    }

    pub fn next_frame(
        &mut self,
        choice: MonitorChoice,
        timeout: Duration,
    ) -> Result<Grab, CaptureError> {
        let deadline = self.platform.now() + timeout;
        // The first look doesn't wait, so what is ready is returned even when
        // there is no time at all.
        let mut wait = Duration::ZERO;
        loop {
            if let Some(grab) = self.look(choice, wait)? {
                return Ok(grab);
            }
            let left = deadline.saturating_duration_since(self.platform.now());
            if left.is_zero() {
                return Ok(self.nothing_new());
            }
            wait = left.min(LONGEST_WAIT);
        }
    }

    /// Takes up to about `wait`, and returns `None` if the caller should look
    /// again.
    fn look(
        &mut self,
        choice: MonitorChoice,
        wait: Duration,
    ) -> Result<Option<Grab>, CaptureError> {
        if self.is_protected() {
            return Ok(self.report_protected(wait));
        }
        let pause = self.retry_at.saturating_duration_since(self.platform.now());
        if !pause.is_zero() {
            self.platform.sleep(pause.min(wait).min(BLOCKED_WAIT));
            return Ok(None);
        }
        let frame = match self.capture(choice, wait) {
            Ok(Some(frame)) => frame,
            Ok(None) => return Ok(None),
            Err(Setback::Refused(error)) => return Err(error),
            Err(Setback::Lost(error)) => {
                self.lose(&error);
                return Ok(None);
            }
        };
        // A prompt may have opened since the check above, and be in the frame.
        if self.is_protected() {
            return Ok(self.report_protected(Duration::ZERO));
        }
        self.seen.insert(choice, self.changes);
        self.told_protected = false;
        self.failing_since = None;
        Ok(Some(Grab::Frame(frame)))
    }

    /// Lets go of everything while the screen is protected, and for a moment
    /// after.
    fn is_protected(&mut self) -> bool {
        let now = self.platform.now();
        if self.platform.is_protected() {
            self.close();
            self.protected_until = Some(now + SETTLE);
        }
        self.protected_until.is_some_and(|until| now < until)
    }

    /// Tells the caller once, without delay. After that there is only waiting.
    fn report_protected(&mut self, wait: Duration) -> Option<Grab> {
        if !std::mem::replace(&mut self.told_protected, true) {
            return Some(Grab::Blocked(ScreenState::Protected));
        }
        self.platform.sleep(wait.min(BLOCKED_WAIT));
        None
    }

    fn nothing_new(&self) -> Grab {
        let now = self.platform.now();
        if self.protected_until.is_some_and(|until| now < until) {
            Grab::Blocked(ScreenState::Protected)
        } else if self.failing_since.is_some_and(|since| now - since >= TOLERANCE) {
            Grab::Blocked(ScreenState::Unavailable)
        } else {
            Grab::Unchanged
        }
    }

    fn capture(&mut self, choice: MonitorChoice, wait: Duration) -> Result<Option<Frame>, Setback> {
        self.follow_monitors()?;
        let chosen = self.choose(choice)?;
        self.open(chosen.clone())?;
        let wait = if self.has_news(choice, chosen.clone()) { Duration::ZERO } else { wait };
        self.refresh(chosen.clone(), wait)?;
        if !self.has_news(choice, chosen.clone()) {
            return Ok(None);
        }
        Ok(Some(self.compose(chosen)?))
    }

    /// Starts over when monitors were added, removed, moved or changed size.
    fn follow_monitors(&mut self) -> WindowsResult<()> {
        let monitors = self.platform.monitors()?;
        if monitors.is_empty() {
            return Err(DXGI_ERROR_NOT_FOUND.into());
        }
        if !self.screens.iter().map(|screen| &screen.info).eq(&monitors) {
            self.close();
            let screens = monitors.into_iter().map(|info| Screen { info, open: None });
            self.screens = screens.collect();
        }
        Ok(())
    }

    fn choose(&self, choice: MonitorChoice) -> Result<Range<usize>, Setback> {
        let count = self.screens.len();
        let one = |index| index..index + 1;
        match choice {
            MonitorChoice::All => Ok(0..count),
            MonitorChoice::Primary => {
                let primary = self.screens.iter().position(|screen| screen.info.primary);
                Ok(one(primary.unwrap_or(0)))
            }
            MonitorChoice::Index(index) if usize::from(index) < count => Ok(one(index.into())),
            MonitorChoice::Index(index) => {
                Err(Setback::Refused(CaptureError::NoSuchMonitor(index)))
            }
        }
    }

    /// Makes sure the chosen screens are being captured, and only those that
    /// somebody still looks at.
    fn open(&mut self, chosen: Range<usize>) -> WindowsResult<()> {
        let now = self.platform.now();
        let mut steady = true;
        for screen in &mut self.screens[chosen] {
            if let Some(open) = &mut screen.open {
                open.used = now;
                steady &= now - open.since >= STEADY;
                continue;
            }
            steady = false;
            let capture = self.platform.open(&screen.info, self.failures)?;
            tracing::debug!(monitor = screen.info.name, path = ?capture.path(), "capture started");
            screen.open = Some(Open { capture, since: now, used: now, changed: 0 });
        }
        if steady {
            self.failures = 0;
        }
        for screen in &mut self.screens {
            screen.open.take_if(|open| now - open.used > IDLE);
        }
        Ok(())
    }

    /// Waits until one of the chosen screens changes.
    fn refresh(&mut self, chosen: Range<usize>, wait: Duration) -> WindowsResult<()> {
        let deadline = self.platform.now() + wait;
        let before = self.changes;
        loop {
            let left = deadline.saturating_duration_since(self.platform.now());
            // Windows can only wait for one screen, so several take turns.
            let turn = if chosen.len() == 1 { left } else { left.min(TURN) };
            for index in chosen.clone() {
                let turn = if self.changes == before { turn } else { Duration::ZERO };
                self.refresh_one(index, turn)?;
            }
            if self.changes != before || self.platform.now() >= deadline {
                return Ok(());
            }
        }
    }

    fn refresh_one(&mut self, index: usize, wait: Duration) -> WindowsResult<()> {
        let Some(open) = &mut self.screens[index].open else {
            return Ok(());
        };
        if open.capture.refresh(wait)? {
            self.changes += 1;
            open.changed = self.changes;
        }
        if open.changed == 0 && self.platform.now() - open.since >= FIRST_PICTURE {
            return Err(DXGI_ERROR_WAIT_TIMEOUT.into());
        }
        Ok(())
    }

    /// Whether there is a complete picture that this choice hasn't been given.
    fn has_news(&self, choice: MonitorChoice, chosen: Range<usize>) -> bool {
        let seen = self.seen.get(&choice).copied().unwrap_or(0);
        let changed = |screen: &Screen| screen.open.as_ref().map_or(0, |open| open.changed);
        let screens = &self.screens[chosen];
        screens.iter().all(|screen| changed(screen) > 0)
            && screens.iter().any(|screen| changed(screen) > seen)
    }

    /// Puts the chosen screens together the way they are arranged on the desktop.
    fn compose(&mut self, chosen: Range<usize>) -> WindowsResult<Frame> {
        let screens = &self.screens[chosen];
        let (left, top, width, height) = bounds(screens.iter().map(|screen| &screen.info));
        let mut frame = blank(width, height, screens.len() > 1).ok_or(E_OUTOFMEMORY)?;
        let at = |info: &MonitorInfo| (info.left.abs_diff(left), info.top.abs_diff(top));
        let open = || screens.iter().filter_map(|s| Some((at(&s.info), &s.open.as_ref()?.capture)));
        for (at, capture) in open() {
            capture.draw_picture(&mut frame, at)?;
        }
        // Pointers go last, because one can stick out onto the next monitor.
        for (at, capture) in open() {
            capture.draw_pointer(&mut frame, at);
        }
        self.path = open().map(|(_, capture)| capture.path()).max();
        Ok(frame)
    }

    /// The first loss is put right at once. After that the pauses grow, so that a
    /// screen that can't be captured doesn't keep the PC busy.
    fn lose(&mut self, error: &Error) {
        let now = self.platform.now();
        self.failures = self.failures.saturating_add(1);
        self.failing_since.get_or_insert(now);
        self.retry_at = now + back_off(self.failures);
        self.close();
        tracing::debug!(%error, failures = self.failures, "capture was lost");
    }

    fn close(&mut self) {
        for screen in &mut self.screens {
            screen.open = None;
        }
        self.seen.clear();
    }
}

fn back_off(failures: u32) -> Duration {
    match failures {
        0 | 1 => Duration::ZERO,
        _ => Duration::from_millis(50 << (failures - 2).min(5)).min(Duration::from_secs(1)),
    }
}

/// The smallest rectangle around all monitors, as left, top, width and height.
fn bounds<'a>(monitors: impl Iterator<Item = &'a MonitorInfo> + Clone) -> (i32, i32, u32, u32) {
    let left = monitors.clone().map(|m| m.left).min().unwrap_or(0);
    let top = monitors.clone().map(|m| m.top).min().unwrap_or(0);
    let width = monitors.clone().map(|m| m.left.abs_diff(left).saturating_add(m.width)).max();
    let height = monitors.map(|m| m.top.abs_diff(top).saturating_add(m.height)).max();
    (left, top, width.unwrap_or(0), height.unwrap_or(0))
}

/// A frame to draw on. Only one with gaps between monitors needs a colour, and
/// filling it would take about as long as capturing.
fn blank(width: u32, height: u32, has_gaps: bool) -> Option<Frame> {
    let mut pixels = vec![0; byte_len(width, height)?];
    if has_gaps {
        fill(&mut pixels, BLACK);
    }
    Some(Frame { width, height, pixels })
}

#[cfg(test)]
mod tests;
