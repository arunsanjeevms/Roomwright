//! Shows a [`Scene`] in the student's windows and passes on what they do there.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    sync::{Arc, Mutex, PoisonError},
};

use rw_proto::{Answer, LetterKind, MessageId};
use rw_student::{Received, Scene, StudentAction};
use slint::{CloseRequestResponse, ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::{
    ui::{BannerWindow, EyesUpWindow, LetterWindow, PanelWindow},
    words,
};

/// Carries the newest scene to the interface thread. Older ones are skipped.
#[derive(Clone)]
pub struct SceneInbox {
    newest: Arc<Mutex<Option<Scene>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl SceneInbox {
    /// `wake` is called from any thread, and has to see to it that
    /// [`StudentWindows::update`] runs on the interface thread.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self { newest: Arc::default(), wake: Arc::new(wake) }
    }

    pub fn put(&self, scene: Scene) {
        *self.newest.lock().unwrap_or_else(PoisonError::into_inner) = Some(scene);
        (self.wake)();
    }

    fn take(&self) -> Option<Scene> {
        self.newest.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// Places windows on the real screen, none of which may take the keyboard away
/// from what the student is doing. Tests stand in for it.
pub trait Placement {
    /// How many monitors there are right now.
    fn monitors(&self) -> usize;
    /// The banner belongs at the top of the main monitor, in the middle.
    fn banner(&self, window: &BannerWindow);
    /// Makes a window cover one monitor.
    fn cover(&self, window: &EyesUpWindow, monitor: usize);
}

type OnDrawn = Box<dyn Fn(&StudentWindows)>;

pub struct StudentWindows {
    act: Box<dyn Fn(StudentAction)>,
    placement: Box<dyn Placement>,
    inbox: SceneInbox,
    scene: RefCell<Scene>,
    on_drawn: RefCell<Option<OnDrawn>>,

    banner: BannerWindow,
    panel: PanelWindow,
    letter: LetterWindow,
    covers: RefCell<Vec<EyesUpWindow>>,
    /// The message on show and what is ticked in it.
    reading: RefCell<Option<MessageId>>,
    picked: Rc<VecModel<bool>>,
}
