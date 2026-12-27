use std::time::Duration;

use rw_proto::{MonitorChoice, MonitorInfo, ScreenState};

use crate::{CaptureError, Frame};

/// Something that produces pictures of a screen.
pub trait ScreenSource: Send {
    /// The monitors, in the order `MonitorChoice::Index` counts them.
    fn monitors(&mut self) -> Result<Vec<MonitorInfo>, CaptureError>;

    /// Waits up to `timeout` for the screen to differ from the last frame
    /// returned for the same `choice`. The first call returns a frame as soon as
    /// there is one.
    ///
    /// While the screen is blocked, every call says so. The first may say it at
    /// once. Later ones wait out `timeout`, so a caller's loop never spins.
    fn next_frame(
        &mut self,
        choice: MonitorChoice,
        timeout: Duration,
    ) -> Result<Grab, CaptureError>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Grab {
    /// The complete picture, because something in it changed.
    Frame(Frame),
    /// Nothing changed in time.
    Unchanged,
    /// There is no picture, and the reason.
    Blocked(ScreenState),
}
