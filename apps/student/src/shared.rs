//! The window with a screen that a teacher shows to the class.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use rw_proto::{InputEvent, ScreenState, StreamId};
use rw_student::{SharedScreen, Showing, StudentAction};
use rw_ui::hands::{self, Held, Pointer};
use slint::{
    CloseRequestResponse, ComponentHandle, Image, PlatformError, Rgba8Pixel, SharedPixelBuffer,
    SharedString, Timer, TimerMode,
};

use crate::{Surroundings, ui::ShareWindow, words};

const TOAST_TIME: Duration = Duration::from_secs(5);

/// What a shared screen looks like now, ready for the window. Copies share the
/// picture.
#[derive(Clone)]
pub enum View {
    Picture(SharedPixelBuffer<Rgba8Pixel>),
    /// Why there is no picture at the moment.
    Paused(ScreenState),
}

impl From<Showing<'_>> for View {
    fn from(showing: Showing<'_>) -> Self {
        match showing {
            Showing::Picture(frame) => {
                let mut picture = SharedPixelBuffer::new(frame.width, frame.height);
                frame.write_rgba(picture.make_mut_bytes());
                Self::Picture(picture)
            }
            Showing::Paused(state) => Self::Paused(state),
        }
    }
}

pub(crate) struct SharedView {
    window: ShareWindow,
    /// What the window is set up for.
    now: RefCell<Option<SharedScreen>>,
    picture: RefCell<Option<SharedPixelBuffer<Rgba8Pixel>>>,
    /// It has come to the front, and the student may put something before it.
    is_raised: Cell<bool>,
    pointer: Pointer,
    toast_timer: Timer,
}

impl SharedView {
    pub fn new() -> Result<Self, PlatformError> {
        Ok(Self {
            window: ShareWindow::new()?,
            now: RefCell::default(),
            picture: RefCell::default(),
            is_raised: Cell::default(),
            pointer: Pointer::default(),
            toast_timer: Timer::default(),
        })
    }

    pub fn window(&self) -> &ShareWindow {
        &self.window
    }

    /// `act` hears what the student does here, and `save` that they want to keep a
    /// picture.
    pub fn connect(
        self: &Rc<Self>,
        act: impl Fn(StudentAction) + Clone + 'static,
        save: impl Fn() + 'static,
    ) {
        let window = &self.window;
        let close = {
            let (view, act) = (Rc::downgrade(self), act.clone());
            move || {
                if view.upgrade().is_some_and(|view| view.window.get_can_close()) {
                    act(StudentAction::CloseShared);
                }
            }
        };
        window.on_dismiss(close.clone());
        // It goes when the desk says so. Without permission, nothing happens.
        window.window().on_close_requested(move || {
            close();
            CloseRequestResponse::KeepWindowShown
        });
        window.on_save_picture(save);
        let input = move |events: Vec<InputEvent>| {
            events.into_iter().for_each(|event| act(StudentAction::UseShared(event)));
        };
        window.on_pointer({
            let (view, input) = (Rc::downgrade(self), input.clone());
            move |kind, button, x, y| {
                if let Some(view) = view.upgrade() {
                    input(view.pointer.event(kind, button, (x, y)).into_iter().collect());
                }
            }
        });
        window.on_wheel({
            let input = input.clone();
            move |dx, dy| input(hands::wheel(dx, dy).into_iter().collect())
        });
        window.on_key({
            let input = input.clone();
            move |text, down, control, alt, windows| {
                input(hands::key(&text, down, Held { control, alt, windows }));
            }
        });
        window.on_let_go(move || input(vec![InputEvent::ReleaseAll]));
    }

    pub fn draw(
        &self,
        shared: Option<&SharedScreen>,
        around: &dyn Surroundings,
    ) -> Result<(), PlatformError> {
        let before = self.now.replace(shared.cloned());
        let window = &self.window;
        let Some(shared) = shared else {
            self.forget_view();
            return window.hide();
        };
        let options = &shared.options;
        let before = before.map(|before| before.options);
        if before.as_ref().is_none_or(|before| before.stream != options.stream) {
            // Otherwise the last one's picture would carry the new one's name.
            self.forget_view();
        }
        window.set_caption(words::shared(shared).into());
        window.set_covering(options.full_screen);
        window.set_can_close(options.can_close);
        window.set_can_save(options.can_save);
        window.set_can_control(options.can_control);
        if before.as_ref().is_none_or(|before| before.full_screen != options.full_screen) {
            // Before it opens, so that it does so where it belongs.
            around.place_shared(window);
            self.is_raised.set(false);
        }
        window.show()?;
        self.keep_in_place(around);
        Ok(())
    }

    /// The student can move, resize and cover the window, unless it has to stay.
    pub fn keep_in_place(&self, around: &dyn Surroundings) {
        let window = self.window.window();
        if !window.is_visible() {
            return;
        }
        if !self.window.get_can_close() && window.is_minimized() {
            window.set_minimized(false);
        }
        if self.covers_everything() {
            around.place_shared(&self.window);
            around.raise_shared(&self.window);
        } else if !self.is_raised.get() {
            self.is_raised.set(around.raise_shared(&self.window));
        }
    }

    /// Whether it lies over the student's work until the teacher takes it away.
    pub fn covers_everything(&self) -> bool {
        let now = self.now.borrow();
        now.as_ref().is_some_and(|shared| shared.options.full_screen && !shared.options.can_close)
    }

    /// The newest picture. One of another share is too late or not for this window.
    pub fn show(&self, stream: StreamId, view: View) {
        if self.now.borrow().as_ref().is_none_or(|shared| shared.options.stream != stream) {
            return;
        }
        match view {
            View::Picture(picture) => {
                self.window.set_picture(Image::from_rgba8(picture.clone()));
                self.window.set_pause(SharedString::new());
                *self.picture.borrow_mut() = Some(picture);
            }
            View::Paused(state) => self.window.set_pause(words::pause(state).into()),
        }
    }

    fn forget_view(&self) {
        *self.picture.borrow_mut() = None;
        self.window.set_picture(Image::default());
        self.window.set_pause(SharedString::new());
        self.window.set_toast(SharedString::new());
        self.pointer.forget();
    }

    pub fn save(&self, around: &dyn Surroundings) {
        let (now, picture) = (self.now.borrow(), self.picture.borrow());
        let (Some(shared), Some(picture)) = (&*now, &*picture) else { return };
        let told = match around.save_picture(&words::whose(shared), picture) {
            Ok(folder) => format!("Saved in {folder}"),
            Err(problem) => format!("It couldn't be saved: {problem}"),
        };
        self.window.set_toast(told.into());
        let window = self.window.as_weak();
        self.toast_timer.start(TimerMode::SingleShot, TOAST_TIME, move || {
            if let Some(window) = window.upgrade() {
                window.set_toast(SharedString::new());
            }
        });
    }
}
