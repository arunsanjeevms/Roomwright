mod bitmap;
mod cursor;
mod duplication;
mod engine;
mod gdi;
mod guard;
mod image;
mod monitors;
mod pointer;

use std::time::{Duration, Instant};

use rw_proto::{MonitorChoice, MonitorInfo, ScreenState};
use windows::{
    Win32::{
        Foundation::E_ACCESSDENIED,
        Graphics::Dxgi::{
            DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
            DXGI_ERROR_MODE_CHANGE_IN_PROGRESS, DXGI_ERROR_SESSION_DISCONNECTED,
        },
        UI::HiDpi::{
            DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            SetThreadDpiAwarenessContext,
        },
    },
    core::{Error, Result as WindowsResult},
};

use self::{
    duplication::Duplication,
    engine::{Capture, Engine, Platform},
    gdi::GdiCapture,
    guard::Guard,
};
use crate::{CaptureError, Grab, ScreenSource};

/// How often in a row duplication may fail before the other way is used.
const DUPLICATION_TRIES: u32 = 4;

/// How pictures of the screen are taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CapturePath {
    /// DXGI Desktop Duplication, which is fast and rests while nothing changes.
    Duplication,
    /// Copying the screen with GDI, which works in more places at a higher cost.
    Gdi,
}

/// The real screen of this PC, with the mouse pointer.
///
/// Sign-in screens and administrator prompts are never captured. While one may be
/// showing, nothing is, and the source reports `ScreenState::Protected`.
///
/// Windows allows a program one duplication of each monitor. So share one source
/// between streams; a second one has to capture the slower way. Drop it when
/// nobody is watching, because an open source costs the PC some work.
pub struct DesktopSource {
    engine: Engine<Windows>,
}

impl DesktopSource {
    pub fn new() -> Self {
        Self::with(Windows { guard: Guard::default(), try_duplication: true })
    }

    /// Always captures the slower way. This is for finding out whether a problem
    /// lies with a graphics driver.
    pub fn without_duplication() -> Self {
        Self::with(Windows { guard: Guard::default(), try_duplication: false })
    }

    fn with(platform: Windows) -> Self {
        Self { engine: Engine::new(platform) }
    }

    /// Whether there would be a picture right now. Nothing is captured to find out.
    pub fn state(&mut self) -> ScreenState {
        if self.engine.is_blocked() { ScreenState::Protected } else { ScreenState::Live }
    }

    /// How the last frame was captured. If the monitors differ, this is the
    /// slower way.
    pub fn capture_path(&self) -> Option<CapturePath> {
        self.engine.path()
    }
}

/// The monitors of this PC, in real pixels. The main one comes first.
pub fn monitors() -> Result<Vec<MonitorInfo>, CaptureError> {
    let _pixels = RealPixels::enter();
    monitors::list().map_err(CaptureError::Monitors)
}

impl Default for DesktopSource {
    fn default() -> Self {
        Self::new()
    }
}

impl ScreenSource for DesktopSource {
    fn monitors(&mut self) -> Result<Vec<MonitorInfo>, CaptureError> {
        let _pixels = RealPixels::enter();
        self.engine.monitors()
    }

    fn next_frame(
        &mut self,
        choice: MonitorChoice,
        timeout: Duration,
    ) -> Result<Grab, CaptureError> {
        let _pixels = RealPixels::enter();
        self.engine.next_frame(choice, timeout)
    }
}

struct Windows {
    guard: Guard,
    try_duplication: bool,
}

impl Platform for Windows {
    fn is_protected(&mut self) -> bool {
        self.guard.is_protected()
    }

    fn monitors(&mut self) -> WindowsResult<Vec<MonitorInfo>> {
        monitors::list()
    }

    fn open(&mut self, monitor: &MonitorInfo, failures: u32) -> WindowsResult<Box<dyn Capture>> {
        if self.try_duplication && failures < DUPLICATION_TRIES {
            match Duplication::open(monitor) {
                Ok(capture) => return Ok(Box::new(capture)),
                Err(error) if is_passing(&error) => return Err(error),
                Err(error) => tracing::info!(monitor = monitor.name, %error, "no duplication"),
            }
        }
        Ok(Box::new(GdiCapture::open(monitor)?))
    }

    fn now(&self) -> Instant {
        Instant::now()
    }

    fn sleep(&mut self, time: Duration) {
        std::thread::sleep(time);
    }
}

/// Whether trying again is likely to help, as it is while Windows changes
/// desktops, resolutions or drivers.
fn is_passing(error: &Error) -> bool {
    [
        E_ACCESSDENIED,
        DXGI_ERROR_ACCESS_LOST,
        DXGI_ERROR_DEVICE_REMOVED,
        DXGI_ERROR_DEVICE_RESET,
        DXGI_ERROR_MODE_CHANGE_IN_PROGRESS,
        DXGI_ERROR_SESSION_DISCONNECTED,
    ]
    .contains(&error.code())
}

/// While this lives, Windows tells the current thread sizes in real pixels,
/// whatever the program's own setting is.
struct RealPixels(DPI_AWARENESS_CONTEXT);

impl RealPixels {
    fn enter() -> Self {
        // SAFETY: the argument is one of the constants made for this call.
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for RealPixels {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: this is the setting that `enter` replaced.
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

/// Reads a name that Windows has padded with zeros.
fn text(wide: &[u16]) -> String {
    let end = wide.iter().position(|unit| *unit == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}
