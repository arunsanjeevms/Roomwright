//! This PC's own screen, for showing it to the class: what captures it, which
//! windows stay out of the picture, and what a student may do on it.

use std::{
    cell::{Cell, OnceCell},
    sync::Arc,
};

use rw_console::OpenScreen;
use rw_media::DesktopSource;
use rw_proto::{InputEvent, MonitorChoice, MonitorInfo};
use rw_ui::handle_of;
use rw_win::{
    input::{Injector, InputQueue, dot},
    place::{self, Area},
};
use slint::{ComponentHandle, PlatformError, Window, winit_030::winit::window::WindowAttributes};

use crate::ui::ShareStrip;

/// What the app needs from the screen it runs on, so that tests can stand in.
pub trait OwnScreen {
    /// What captures it.
    fn open(&self) -> OpenScreen;
    fn monitors(&self) -> Vec<MonitorInfo>;
    /// Keeps a window out of the picture, or lets it be in it again.
    fn keep_out(&self, window: &Window, out: bool);
    /// Makes the strip that lies on the shared monitor. It must never take the
    /// keyboard away from what the teacher is doing.
    fn strip(&self) -> Result<ShareStrip, PlatformError>;
    /// Puts the strip at the top of the monitor that the class sees.
    fn place_strip(&self, strip: &ShareStrip, choice: MonitorChoice);
    /// Carries out what a student does who may use this screen.
    fn input(&self, event: InputEvent, choice: MonitorChoice);
}

thread_local! {
    /// How the windows are made that this thread is making right now.
    static KEPT_OUT: Cell<bool> = const { Cell::new(false) };
    static QUIET: Cell<bool> = const { Cell::new(false) };
}

/// For the program's window hook. A window that opens while the class is watching
/// has to be out of the picture from the beginning.
pub fn window_attributes(mut attributes: WindowAttributes) -> WindowAttributes {
    if KEPT_OUT.get() {
        attributes = attributes.with_content_protected(true);
    }
    if QUIET.get() {
        attributes = attributes.with_active(false);
    }
    attributes
}

/// The real thing.
#[derive(Default)]
pub struct RealScreen {
    /// Made-up students have no business with the real mouse and keyboard.
    pub for_practice: bool,
    /// From the first time a student uses it.
    queue: OnceCell<InputQueue>,
}

impl RealScreen {
    pub fn new(for_practice: bool) -> Self {
        Self { for_practice, ..Self::default() }
    }
}

impl OwnScreen for RealScreen {
    fn open(&self) -> OpenScreen {
        Arc::new(|| Ok(Box::new(DesktopSource::new())))
    }

    fn monitors(&self) -> Vec<MonitorInfo> {
        rw_media::monitors().unwrap_or_default()
    }

    fn keep_out(&self, window: &Window, out: bool) {
        KEPT_OUT.set(out);
        if let Some(handle) = handle_of(window)
            && let Err(error) = place::leave_out_of_pictures(handle, out)
        {
            tracing::error!(%error, "the class may see a window of Roomwright");
        }
    }

    fn strip(&self) -> Result<ShareStrip, PlatformError> {
        QUIET.set(true);
        let strip = ShareStrip::new();
        QUIET.set(false);
        strip
    }

    fn place_strip(&self, strip: &ShareStrip, choice: MonitorChoice) {
        let monitors = self.monitors();
        // One that has only just been opened is placed the next time.
        let (Some(monitor), Some(handle)) = (under(choice, &monitors), handle_of(strip.window()))
        else {
            return;
        };
        let size = strip.window().size();
        let (width, height) = (size.width as i32, size.height as i32);
        let left = monitor.left + (monitor.width as i32 - width) / 2;
        let area = Area { left, top: monitor.top, width, height };
        if let Err(error) = place::on_top(handle, area) {
            tracing::warn!(%error, "the strip is not where it should be");
        }
    }

    fn input(&self, event: InputEvent, choice: MonitorChoice) {
        if self.for_practice {
            return;
        }
        let queue = self
            .queue
            .get_or_init(|| InputQueue::new(for_a_student).expect("Windows can start a thread"));
        queue.add(event, choice);
    }
}

/// Looks where something would go right before it does.
fn for_a_student(injector: &mut Injector, event: InputEvent, choice: MonitorChoice) {
    let monitors = rw_media::monitors().unwrap_or_default();
    let in_roomwright = match event {
        InputEvent::Button { x, y, .. } => {
            dot((x, y), choice, &monitors).is_some_and(place::is_own_at)
        }
        InputEvent::Wheel { .. } => place::is_own_under_pointer(),
        InputEvent::Key { .. } | InputEvent::Text(_) => place::is_own_in_front(),
        InputEvent::Move { .. } | InputEvent::ReleaseAll => false,
    };
    if is_allowed(event, in_roomwright)
        && let Err(error) = injector.apply(event, choice, &monitors)
    {
        // Windows shields programs that run with more rights than this one.
        tracing::debug!(%error, "a student's input could not be passed on");
    }
}

/// The monitor to put something on that belongs to this picture.
fn under(choice: MonitorChoice, monitors: &[MonitorInfo]) -> Option<&MonitorInfo> {
    let main = || monitors.iter().find(|monitor| monitor.primary).or(monitors.first());
    match choice {
        MonitorChoice::Index(index) => monitors.get(usize::from(index)).or_else(main),
        MonitorChoice::Primary | MonitorChoice::All => main(),
    }
}

/// Roomwright's own windows show the whole class and control it. A student who
/// uses the teacher's screen can't do anything in them but let go.
fn is_allowed(event: InputEvent, in_roomwright: bool) -> bool {
    let is_harmless = matches!(
        event,
        InputEvent::Move { .. }
            | InputEvent::ReleaseAll
            | InputEvent::Button { down: false, .. }
            | InputEvent::Key { down: false, .. }
    );
    is_harmless || !in_roomwright
}

#[cfg(test)]
mod tests {
    use rw_proto::PointerButton;

    use super::*;

    #[test]
    fn a_student_cannot_use_roomwright_itself() {
        let click = |down| InputEvent::Button { button: PointerButton::Left, down, x: 0, y: 0 };
        let key = |down| InputEvent::Key { key: 0x0D, down };
        for event in
            [click(true), key(true), InputEvent::Text('a'), InputEvent::Wheel { dx: 0, dy: 120 }]
        {
            assert!(is_allowed(event, false), "{event:?}");
            assert!(!is_allowed(event, true), "{event:?}");
        }
        // Otherwise a key or button could stay down for good.
        for event in
            [click(false), key(false), InputEvent::ReleaseAll, InputEvent::Move { x: 1, y: 1 }]
        {
            assert!(is_allowed(event, true), "{event:?}");
        }
    }

    #[test]
    fn the_strip_lies_on_the_monitor_that_is_shown() {
        let monitor = |left, primary| MonitorInfo {
            name: String::new(),
            left,
            top: 0,
            width: 1920,
            height: 1080,
            primary,
        };
        let two = [monitor(-1920, false), monitor(0, true)];
        let left = |choice| under(choice, &two).map(|monitor| monitor.left);
        assert_eq!(left(MonitorChoice::Index(0)), Some(-1920));
        assert_eq!(left(MonitorChoice::Primary), Some(0));
        assert_eq!(left(MonitorChoice::All), Some(0));
        assert_eq!(left(MonitorChoice::Index(4)), Some(0), "that one was unplugged");
        assert_eq!(under(MonitorChoice::Primary, &[]), None);
    }
}
