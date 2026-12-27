//! Renders real windows without a screen.
//!
//! Tests use it to click through the interface, and the guide's pictures come
//! from it. So do the made-up PCs of the practice class. Nothing appears on the
//! desktop, so it is safe to run anywhere.

use std::{
    cell::RefCell,
    fs::File,
    io::{self, BufWriter},
    path::Path,
    rc::{Rc, Weak},
    time::Duration,
};

use slint::{
    ComponentHandle, LogicalPosition, LogicalSize, PhysicalSize, PlatformError, Rgba8Pixel,
    SharedPixelBuffer, SharedString,
    platform::{
        Clipboard, Key, Platform, PointerEventButton, WindowAdapter, WindowEvent,
        software_renderer::{
            MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType, TargetPixel,
        },
    },
};

const BEGINNING: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Props {
    clock: RefCell<Duration>,
    clipboard: RefCell<String>,
    windows: RefCell<Vec<Weak<MinimalSoftwareWindow>>>,
}

struct Offscreen(Rc<Props>);

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        let mut windows = self.0.windows.borrow_mut();
        windows.retain(|window| window.strong_count() > 0);
        windows.push(Rc::downgrade(&window));
        Ok(window)
    }

    fn duration_since_start(&self) -> Duration {
        *self.0.clock.borrow()
    }

    fn set_clipboard_text(&self, text: &str, clipboard: Clipboard) {
        if clipboard == Clipboard::DefaultClipboard {
            text.clone_into(&mut self.0.clipboard.borrow_mut());
        }
    }

    fn clipboard_text(&self, clipboard: Clipboard) -> Option<String> {
        (clipboard == Clipboard::DefaultClipboard).then(|| self.0.clipboard.borrow().clone())
    }
}

/// The clock and clipboard of every off-screen window on this thread. Time only
/// passes when someone says so, which makes animations and timers repeatable.
#[derive(Clone)]
pub struct Stage(Rc<Props>);

impl Stage {
    /// Makes this thread draw off-screen. Call it once, before any window.
    pub fn set_up() -> Result<Self, PlatformError> {
        let props = Rc::<Props>::default();
        *props.clock.borrow_mut() = BEGINNING;
        slint::platform::set_platform(Box::new(Offscreen(Rc::clone(&props))))
            .map_err(|error| PlatformError::Other(error.to_string()))?;
        Ok(Self(props))
    }

    /// What the windows here copy to and paste from.
    pub fn clipboard(&self) -> &RefCell<String> {
        &self.0.clipboard
    }

    /// Moves the clock to this long after the beginning, for windows that live
    /// in real time. It never goes back.
    pub fn catch_up(&self, time: Duration) {
        let mut clock = self.0.clock.borrow_mut();
        *clock = (*clock).max(BEGINNING + time);
        drop(clock);
        slint::platform::update_timers_and_animations();
    }

    /// Lets time pass in small steps, as it would on screen.
    pub fn wait(&self, time: Duration) {
        const STEP: Duration = Duration::from_millis(16);
        let now = || *self.0.clock.borrow();
        let end = now() + time;
        while now() < end {
            let next = (now() + STEP).min(end);
            *self.0.clock.borrow_mut() = next;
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
        self.place(window, width, height, scale)?;
        window.window().dispatch_event(WindowEvent::WindowActiveChanged(true));
        let actor = self.on(window);
        // The first pass lays things out, which can change what comes next.
        actor.picture()?;
        self.wait(Duration::from_millis(50));
        Ok(actor)
    }

    fn place(
        &self,
        window: &impl ComponentHandle,
        width: f32,
        height: f32,
        scale: f32,
    ) -> Result<(), PlatformError> {
        window.window().dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: scale });
        window.window().set_size(PhysicalSize::new(
            (width * scale).round() as u32,
            (height * scale).round() as u32,
        ));
        window.show()?;
        window
            .window()
            .dispatch_event(WindowEvent::Resized { size: LogicalSize::new(width, height) });
        Ok(())
    }

    fn adapter(&self, window: &slint::Window) -> Option<Rc<MinimalSoftwareWindow>> {
        let windows = self.0.windows.borrow();
        windows.iter().filter_map(Weak::upgrade).find(|own| std::ptr::eq(own.window(), window))
    }

    /// Whether a window would look different from the last time it was drawn or
    /// asked about.
    pub fn has_changed(&self, window: &impl ComponentHandle) -> bool {
        self.adapter(window.window()).is_some_and(|adapter| adapter.draw_if_needed(|_| ()))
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

    pub fn drag(&self, from: (f32, f32), to: (f32, f32)) {
        self.press(from.0, from.1, PointerEventButton::Left);
        for step in 1..=8 {
            let part = step as f32 / 8.0;
            self.move_to(from.0 + (to.0 - from.0) * part, from.1 + (to.1 - from.1) * part);
        }
        self.release(to.0, to.1, PointerEventButton::Left);
        self.stage.wait(Duration::from_millis(600));
    }

    pub fn scroll(&self, x: f32, y: f32, delta_y: f32) {
        let position = LogicalPosition::new(x, y);
        self.move_to(x, y);
        self.send(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y });
        self.stage.wait(Duration::from_millis(200));
    }

    pub fn key(&self, key: impl Into<SharedString>) {
        let text = key.into();
        self.send(WindowEvent::KeyPressed { text: text.clone() });
        self.send(WindowEvent::KeyReleased { text });
    }

    /// Holds a modifier while something else happens.
    pub fn holding(&self, modifier: Key, action: impl FnOnce(&Self)) {
        self.send(WindowEvent::KeyPressed { text: modifier.into() });
        action(self);
        self.send(WindowEvent::KeyReleased { text: modifier.into() });
    }

    pub fn type_text(&self, text: &str) {
        for letter in text.chars() {
            self.key(SharedString::from(letter));
        }
    }

    pub fn wait(&self, time: Duration) {
        self.stage.wait(time);
    }

    /// Draws the window as it looks right now.
    pub fn picture(&self) -> Result<SharedPixelBuffer<Rgba8Pixel>, PlatformError> {
        self.window.window().take_snapshot()
    }

    pub fn save(&self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        save_png(path, &self.picture()?)?;
        Ok(())
    }
}

/// A picture made of several windows, one above the other, such as everything
/// on a PC's screen.
pub struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<PremultipliedRgbaColor>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        let (width, height) = (width as usize, height as usize);
        Self { width, height, pixels: vec![TargetPixel::from_rgb(0, 0, 0); width * height] }
    }

    /// Draws a window with its top left corner here. Whatever doesn't fit is left
    /// out.
    pub fn draw(
        &mut self,
        stage: &Stage,
        window: &impl ComponentHandle,
        (left, top): (u32, u32),
        (width, height): (f32, f32),
    ) -> Result<(), PlatformError> {
        let size = PhysicalSize::new(width.round() as u32, height.round() as u32);
        if window.window().size() != size || !window.window().is_visible() {
            stage.place(window, width, height, 1.0)?;
        }
        let Some(adapter) = stage.adapter(window.window()) else {
            return Err(PlatformError::Other("the window belongs to another stage".into()));
        };
        self.draw_adapter(&adapter, (left as usize, top as usize), size);
        Ok(())
    }

    fn draw_adapter(
        &mut self,
        adapter: &MinimalSoftwareWindow,
        (left, top): (usize, usize),
        size: PhysicalSize,
    ) {
        let (width, height) = (size.width as usize, size.height as usize);
        if width == 0 || height == 0 {
            return;
        }
        adapter.request_redraw();
        if (left, top, width, height) == (0, 0, self.width, self.height) {
            adapter.draw_if_needed(|renderer| {
                renderer.render(&mut self.pixels, width);
            });
            return;
        }
        // On its own first, because a window that is partly see-through would wipe
        // out what is below it.
        let mut own = vec![PremultipliedRgbaColor::background(); width * height];
        adapter.draw_if_needed(|renderer| {
            renderer.render(&mut own, width);
        });
        for (row, line) in own.chunks_exact(width).enumerate().take(self.height.saturating_sub(top))
        {
            let start = (top + row) * self.width;
            let below =
                &mut self.pixels[(start + left).min(start + self.width)..start + self.width];
            for (below, pixel) in below.iter_mut().zip(line) {
                below.blend(*pixel);
            }
        }
    }

    /// Fills a rectangle. Whatever doesn't fit is left out.
    pub fn fill(&mut self, (left, top): (u32, u32), (width, height): (u32, u32), rgba: [u8; 4]) {
        let [red, green, blue, alpha] = rgba;
        let part = |value: u8| (u16::from(value) * u16::from(alpha) / 255) as u8;
        let colour =
            PremultipliedRgbaColor { red: part(red), green: part(green), blue: part(blue), alpha };
        let columns = (left as usize).min(self.width)..((left + width) as usize).min(self.width);
        for row in (top as usize).min(self.height)..((top + height) as usize).min(self.height) {
            let start = row * self.width;
            let line = &mut self.pixels[start + columns.start..start + columns.end];
            PremultipliedRgbaColor::blend_slice(line, colour);
        }
    }

    /// Blue, green, red and 255 for every pixel, the way screens are captured.
    pub fn to_bgra(&self) -> Vec<u8> {
        self.pixels.iter().flat_map(|pixel| [pixel.blue, pixel.green, pixel.red, 255]).collect()
    }
}

/// Saves a picture as a PNG file, creating the folder if needed.
pub fn save_png(path: &Path, picture: &SharedPixelBuffer<Rgba8Pixel>) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut encoder =
        png::Encoder::new(BufWriter::new(File::create(path)?), picture.width(), picture.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(picture.as_bytes())?;
    writer.finish()?;
    Ok(())
}
