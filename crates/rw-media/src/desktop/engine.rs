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
