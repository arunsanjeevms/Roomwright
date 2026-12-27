//! Renders real windows without a screen.
//!
//! Tests use it to click through the interface, and the guide's pictures come
//! from it. Nothing appears on the desktop, so it is safe to run anywhere.

use std::{
    cell::RefCell,
    fs::File,
    io::{self, BufWriter},
    path::Path,
    rc::Rc,
    time::Duration,
};

use slint::{
    ComponentHandle, LogicalPosition, LogicalSize, PhysicalSize, PlatformError, Rgba8Pixel,
    SharedPixelBuffer, SharedString,
    platform::{
        Key, Platform, PointerEventButton, WindowAdapter, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
};

struct Offscreen {
    clock: Rc<RefCell<Duration>>,
}

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }

    fn duration_since_start(&self) -> Duration {
        *self.clock.borrow()
    }
}

/// The clock every off-screen window on this thread runs on. Time only passes
/// when a test says so, which makes animations and timers repeatable.
#[derive(Clone)]
pub struct Stage {
    clock: Rc<RefCell<Duration>>,
}
