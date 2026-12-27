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
