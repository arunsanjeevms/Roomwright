//! Asks who is teaching, before anything connects.

use std::{cell::RefCell, rc::Rc, time::Duration};

use rw_link::Identity;
use slint::{ComponentHandle, ModelRc, PlatformError, SharedString, Timer, TimerMode, VecModel};

use crate::{
    profiles::{Profile, ProfileError, Profiles},
    teachers::rows,
    ui::SignInWindow,
};

/// Opening a lock takes a moment on purpose. Before that, the window says so.
const DRAW_FIRST: Duration = Duration::from_millis(40);

/// Takes over once somebody has signed in.
type Opened = Box<dyn FnOnce(u32, Identity)>;

pub struct SignIn {
    window: SignInWindow,
    profiles: Profiles,
    teachers: Vec<Profile>,
    timer: Timer,
    opened: RefCell<Option<Opened>>,
}

impl SignIn {
    /// The window isn't on the screen yet.
    pub fn new(
        profiles: Profiles,
        teachers: Vec<Profile>,
        opened: impl FnOnce(u32, Identity) + 'static,
    ) -> Result<Rc<Self>, PlatformError> {
        let window = SignInWindow::new()?;
        window.set_teachers(ModelRc::new(VecModel::from(rows(&teachers, None))));
        window.set_has_locks(teachers.iter().any(|teacher| teacher.has_password));
        let latest = profiles.latest();
        let place = teachers.iter().position(|teacher| teacher.id == latest).unwrap_or(0);
        window.set_chosen(place as i32);
        let opened: Opened = Box::new(opened);
        let timer = Timer::default();
        let opened = RefCell::new(Some(opened));
        let sign_in = Rc::new(Self { window, profiles, teachers, timer, opened });
        sign_in.connect();
        Ok(sign_in)
    }

    pub fn window(&self) -> &SignInWindow {
        &self.window
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.window.on_touched(move || {
            if let Some(sign_in) = weak.upgrade() {
                sign_in.window.set_problem(SharedString::new());
            }
        });
        let weak = Rc::downgrade(self);
        self.window.on_sign_in(move || {
            let Some(sign_in) = weak.upgrade() else { return };
            sign_in.window.set_busy(true);
            let weak = weak.clone();
            sign_in.timer.start(TimerMode::SingleShot, DRAW_FIRST, move || {
                if let Some(sign_in) = weak.upgrade() {
                    sign_in.open();
                }
            });
        });
    }

    fn open(&self) {
        let window = &self.window;
        window.set_busy(false);
        let place = usize::try_from(window.get_chosen()).unwrap_or(0);
        let Some(teacher) = self.teachers.get(place) else { return };
        match self.profiles.open(teacher.id, &window.get_password()) {
            Ok(identity) => {
                window.set_password(SharedString::new());
                self.profiles.remember(teacher.id);
                if let Some(opened) = self.opened.take() {
                    opened(teacher.id, identity);
                    let _ = window.hide();
                }
            }
            Err(ProfileError::WrongPassword) => {
                window.set_password(SharedString::new());
                window.set_problem("That isn't the password.".into());
                window.invoke_take_keyboard();
            }
            Err(error) => {
                tracing::error!(%error, "a teacher can't sign in");
                window.set_problem(format!("It didn't work: {error}.").into());
            }
        }
    }
}
