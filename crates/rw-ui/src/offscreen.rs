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

impl Stage {
    /// Makes this thread draw off-screen. Call it once, before any window.
    pub fn set_up() -> Result<Self, PlatformError> {
        let clock = Rc::new(RefCell::new(Duration::from_secs(1)));
        slint::platform::set_platform(Box::new(Offscreen { clock: Rc::clone(&clock) }))
            .map_err(|error| PlatformError::Other(error.to_string()))?;
        Ok(Self { clock })
    }

    /// Lets time pass in small steps, as it would on screen.
    pub fn wait(&self, time: Duration) {
        const STEP: Duration = Duration::from_millis(16);
        let end = *self.clock.borrow() + time;
        while *self.clock.borrow() < end {
            let next = (*self.clock.borrow() + STEP).min(end);
            *self.clock.borrow_mut() = next;
            slint::platform::update_timers_and_animations();
        }
    }

    /// Puts a window on the stage at a size in logical pixels.
    pub fn show<'a, W: ComponentHandle>(
        &'a self,
        window: &'a W,
        width: f32,
        height: f32,
        scale: f32,
    ) -> Result<Actor<'a, W>, PlatformError> {
        window.window().dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: scale });
        window.window().set_size(PhysicalSize::new(
            (width * scale).round() as u32,
            (height * scale).round() as u32,
        ));
        window.show()?;
        window
            .window()
            .dispatch_event(WindowEvent::Resized { size: LogicalSize::new(width, height) });
        window.window().dispatch_event(WindowEvent::WindowActiveChanged(true));
        let actor = self.on(window);
        // The first pass lays things out, which can change what comes next.
        actor.picture()?;
        self.wait(Duration::from_millis(50));
        Ok(actor)
    }

    /// Uses a window that is on the stage already.
    pub fn on<'a, W: ComponentHandle>(&'a self, window: &'a W) -> Actor<'a, W> {
        Actor { stage: self, window }
    }
}

/// A window on the stage, ready to be used the way a person would.
pub struct Actor<'a, W> {
    stage: &'a Stage,
    window: &'a W,
}

impl<W: ComponentHandle> Actor<'_, W> {
    fn send(&self, event: WindowEvent) {
        self.window.window().dispatch_event(event);
        self.stage.wait(Duration::from_millis(16));
    }

    pub fn move_to(&self, x: f32, y: f32) {
        self.send(WindowEvent::PointerMoved { position: LogicalPosition::new(x, y) });
    }

    pub fn press(&self, x: f32, y: f32, button: PointerEventButton) {
        self.move_to(x, y);
        self.send(WindowEvent::PointerPressed { position: LogicalPosition::new(x, y), button });
    }

    pub fn release(&self, x: f32, y: f32, button: PointerEventButton) {
        self.send(WindowEvent::PointerReleased { position: LogicalPosition::new(x, y), button });
    }

    pub fn click(&self, x: f32, y: f32) {
        self.press(x, y, PointerEventButton::Left);
        self.release(x, y, PointerEventButton::Left);
        // Longer than a double click, so clicks in a row stay separate.
        self.stage.wait(Duration::from_millis(600));
    }

    pub fn right_click(&self, x: f32, y: f32) {
        self.press(x, y, PointerEventButton::Right);
        self.release(x, y, PointerEventButton::Right);
        self.stage.wait(Duration::from_millis(100));
    }

    pub fn double_click(&self, x: f32, y: f32) {
        for _ in 0..2 {
            self.press(x, y, PointerEventButton::Left);
            self.release(x, y, PointerEventButton::Left);
        }
        self.stage.wait(Duration::from_millis(600));
    }
}
