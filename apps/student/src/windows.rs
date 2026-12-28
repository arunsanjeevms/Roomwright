//! Shows a [`Scene`] in the student's windows and passes on what they do there.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::{Rc, Weak},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use rw_proto::{Answer, LetterKind, MessageId, StreamId};
use rw_student::{Received, Scene, StudentAction};
use slint::{
    CloseRequestResponse, ComponentHandle, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer,
    SharedString, VecModel,
};

use crate::{
    shared::{SharedView, View},
    ui::{BannerWindow, EyesUpWindow, LetterWindow, PanelWindow, ShareWindow},
    words,
};

#[derive(Default)]
struct Newest {
    scene: Option<Scene>,
    view: Option<(StreamId, View)>,
}

/// Carries the newest scene, and the newest picture of a shared screen, to the
/// interface thread. Older ones are skipped.
#[derive(Clone)]
pub struct SceneInbox {
    newest: Arc<Mutex<Newest>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl SceneInbox {
    /// `wake` is called from any thread, and has to see to it that
    /// [`StudentWindows::update`] runs on the interface thread.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self { newest: Arc::default(), wake: Arc::new(wake) }
    }

    pub fn put(&self, scene: Scene) {
        self.newest().scene = Some(scene);
        (self.wake)();
    }

    /// A picture shows only in a scene with this share.
    pub fn put_view(&self, stream: StreamId, view: View) {
        self.newest().view = Some((stream, view));
        (self.wake)();
    }

    fn newest(&self) -> MutexGuard<'_, Newest> {
        self.newest.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What the windows need from the PC they are on. Tests and the practice class
/// stand in for it. No window may take the keyboard away from what the student is
/// doing.
pub trait Surroundings {
    /// How many monitors there are right now.
    fn monitors(&self) -> usize;
    /// The banner belongs at the top of the main monitor, in the middle.
    fn banner(&self, window: &BannerWindow);
    /// Makes a window cover one monitor.
    fn cover(&self, window: &EyesUpWindow, monitor: usize);
    /// A shared screen covers the main monitor, or opens beside the student's work.
    fn place_shared(&self, window: &ShareWindow);
    /// Brings it to the front, where it stays if the student can't close it. False
    /// if Windows doesn't know the window yet, right after it has been opened.
    fn raise_shared(&self, window: &ShareWindow) -> bool;
    /// Brings a message in front of a shared screen, wherever it is.
    fn raise_letter(&self, window: &LetterWindow);
    /// Keeps a picture for the student and says in which folder.
    fn save_picture(
        &self,
        name: &str,
        picture: &SharedPixelBuffer<Rgba8Pixel>,
    ) -> Result<String, String>;
}

/// For windows that are only drawn as pictures: they have one monitor to
/// themselves, and nothing needs a place.
pub struct OnlyDrawn;

impl Surroundings for OnlyDrawn {
    fn monitors(&self) -> usize {
        1
    }
    fn banner(&self, _window: &BannerWindow) {}
    fn cover(&self, _window: &EyesUpWindow, _monitor: usize) {}
    fn place_shared(&self, _window: &ShareWindow) {}
    fn raise_shared(&self, _window: &ShareWindow) -> bool {
        true
    }
    fn raise_letter(&self, _window: &LetterWindow) {}
    fn save_picture(
        &self,
        _name: &str,
        _picture: &SharedPixelBuffer<Rgba8Pixel>,
    ) -> Result<String, String> {
        Err("this PC is made up".into())
    }
}

type OnDrawn = Box<dyn Fn(&StudentWindows)>;

pub struct StudentWindows {
    act: Rc<dyn Fn(StudentAction)>,
    around: Box<dyn Surroundings>,
    inbox: SceneInbox,
    scene: RefCell<Scene>,
    on_drawn: RefCell<Option<OnDrawn>>,

    banner: BannerWindow,
    panel: PanelWindow,
    letter: LetterWindow,
    shared: Rc<SharedView>,
    covers: RefCell<Vec<EyesUpWindow>>,
    /// The message on show and what is ticked in it.
    reading: RefCell<Option<MessageId>>,
    picked: Rc<VecModel<bool>>,
    /// Half-finished answers to questions that a message pushed aside.
    drafts: RefCell<HashMap<MessageId, Draft>>,
}

struct Draft {
    picked: Vec<bool>,
    answer: SharedString,
}

impl StudentWindows {
    pub fn new(
        pc_name: &str,
        inbox: SceneInbox,
        around: Box<dyn Surroundings>,
        act: Rc<dyn Fn(StudentAction)>,
    ) -> Result<Rc<Self>, slint::PlatformError> {
        let windows = Rc::new(Self {
            act,
            around,
            inbox,
            scene: RefCell::default(),
            on_drawn: RefCell::default(),
            banner: BannerWindow::new()?,
            panel: PanelWindow::new()?,
            letter: LetterWindow::new()?,
            shared: Rc::new(SharedView::new()?),
            covers: RefCell::default(),
            reading: RefCell::default(),
            picked: Rc::default(),
            drafts: RefCell::default(),
        });
        windows.panel.set_pc_name(pc_name.into());
        windows.panel.set_version(env!("CARGO_PKG_VERSION").into());
        windows.letter.set_picked(ModelRc::from(Rc::clone(&windows.picked)));
        windows.connect();
        windows.draw(&Scene::default());
        Ok(windows)
    }

    fn connect(self: &Rc<Self>) {
        let with = |action: fn(&Self)| {
            let windows: Weak<Self> = Rc::downgrade(self);
            move || {
                if let Some(windows) = windows.upgrade() {
                    action(&windows);
                }
            }
        };
        self.panel.on_hand_changed({
            let windows = Rc::downgrade(self);
            move |up| {
                if let Some(windows) = windows.upgrade() {
                    windows.raise_hand(up);
                }
            }
        });
        self.letter.on_pick({
            let windows = Rc::downgrade(self);
            move |index| {
                if let Some(windows) = windows.upgrade() {
                    windows.pick(usize::try_from(index).unwrap_or(0));
                }
            }
        });
        self.letter.on_answer_edited(with(Self::check_answer));
        self.letter.on_send(with(|windows| {
            let answer = windows.answer();
            if let Some(id) = *windows.reading.borrow() {
                (windows.act)(StudentAction::Answer { id, answer });
            }
        }));
        self.letter.on_dismiss(with(Self::dismiss));
        // The window's own close button does what "Got it" does, and nothing for
        // a question or a message that has to stay.
        let close = with(Self::dismiss);
        self.letter.window().on_close_requested(move || {
            close();
            CloseRequestResponse::KeepWindowShown
        });
        let act = Rc::clone(&self.act);
        self.shared.connect(
            move |action| act(action),
            with(|windows| windows.shared.save(&*windows.around)),
        );
        // It is only a strip, but Alt+F4 could reach it.
        self.banner.window().on_close_requested(|| CloseRequestResponse::KeepWindowShown);
    }

    /// Shows whatever has come in since the last time.
    pub fn update(&self) {
        let Newest { scene, view } = std::mem::take(&mut *self.inbox.newest());
        if let Some(scene) = scene
            && scene != *self.scene.borrow()
        {
            self.draw(&scene);
            *self.scene.borrow_mut() = scene;
            if let Some(on_drawn) = &*self.on_drawn.borrow() {
                on_drawn(self);
            }
        }
        if let Some((stream, view)) = view {
            self.shared.show(stream, view);
        }
    }

    /// Calls back whenever something new is on show, starting now.
    pub fn on_drawn(&self, on_drawn: impl Fn(&Self) + 'static) {
        on_drawn(self);
        *self.on_drawn.borrow_mut() = Some(Box::new(on_drawn));
    }

    /// Puts the windows that have a fixed place back there. Call it now and then:
    /// monitors come and go, and other programs also want to be on top.
    pub fn keep_in_place(&self) {
        let scene = self.scene.borrow();
        // From back to front, as when they are drawn.
        self.shared.keep_in_place(&*self.around);
        if self.shared.covers_everything() && !scene.letters.is_empty() {
            self.around.raise_letter(&self.letter);
        }
        if scene.eyes_up.is_some()
            && let Err(error) = self.draw_covers(&scene)
        {
            tracing::error!(%error, "a monitor could not be covered");
        }
        if self.banner.window().is_visible() {
            self.around.banner(&self.banner);
        }
    }

    pub fn raise_hand(&self, up: bool) {
        (self.act)(StudentAction::RaiseHand(up));
    }

    pub fn is_hand_up(&self) -> bool {
        self.scene.borrow().hand_up
    }

    pub fn summary(&self) -> String {
        words::summary(&self.scene.borrow().watching)
    }

    pub fn panel(&self) -> &PanelWindow {
        &self.panel
    }

    pub fn banner(&self) -> &BannerWindow {
        &self.banner
    }

    pub fn letter(&self) -> &LetterWindow {
        &self.letter
    }

    pub fn shared(&self) -> &ShareWindow {
        self.shared.window()
    }

    pub fn covers(&self) -> Vec<EyesUpWindow> {
        self.covers.borrow().iter().map(ComponentHandle::clone_strong).collect()
    }

    fn draw(&self, scene: &Scene) {
        if let Err(error) = self.try_draw(scene) {
            tracing::error!(%error, "a window could not be shown");
        }
    }

    fn try_draw(&self, scene: &Scene) -> Result<(), slint::PlatformError> {
        self.panel.set_viewers(list(words::viewers(&scene.watching)));
        self.panel.set_hand_up(scene.hand_up);
        // From back to front.
        self.shared.draw(scene.shared.as_ref(), &*self.around)?;
        self.draw_letter(&scene.letters)?;
        if scene.shared.is_some() && !scene.letters.is_empty() {
            self.around.raise_letter(&self.letter);
        }
        self.draw_covers(scene)?;
        match words::banner(scene) {
            Some((kind, text)) => {
                self.banner.set_kind(kind);
                self.banner.set_text(text.into());
                self.banner.show()?;
                self.around.banner(&self.banner);
            }
            None => self.banner.hide()?,
        }
        Ok(())
    }

    fn draw_covers(&self, scene: &Scene) -> Result<(), slint::PlatformError> {
        let mut covers = self.covers.borrow_mut();
        let Some(eyes_up) = &scene.eyes_up else {
            for cover in covers.drain(..) {
                cover.hide()?;
            }
            return Ok(());
        };
        let monitors = self.around.monitors().max(1);
        let still_needed = monitors.min(covers.len());
        for cover in covers.drain(still_needed..) {
            cover.hide()?;
        }
        let text = if eyes_up.text.trim().is_empty() { "Eyes up, please" } else { &eyes_up.text };
        for monitor in 0..monitors {
            if monitor == covers.len() {
                let cover = EyesUpWindow::new()?;
                cover.window().on_close_requested(|| CloseRequestResponse::KeepWindowShown);
                covers.push(cover);
            }
            let cover = &covers[monitor];
            cover.set_text(text.into());
            cover.set_from(eyes_up.from.as_str().into());
            if !cover.window().is_visible() {
                cover.show()?;
            }
            self.around.cover(cover, monitor);
        }
        Ok(())
    }

    fn draw_letter(&self, letters: &[Received]) -> Result<(), slint::PlatformError> {
        let window = &self.letter;
        let id = letters.first().map(|first| first.letter.id);
        // Don't disturb an answer in progress when another message arrives.
        let before = self.reading.replace(id);
        if before != id {
            let mut drafts = self.drafts.borrow_mut();
            if let Some(before) = before {
                let picked = self.picked.iter().collect();
                drafts.insert(before, Draft { picked, answer: window.get_answer() });
            }
            drafts.retain(|id, _| letters.iter().any(|waiting| waiting.letter.id == *id));
        }
        let Some(first) = letters.first() else {
            return window.hide();
        };
        window.set_from(first.from.as_str().into());
        window.set_text(first.letter.text.as_str().into());
        window.set_can_close(first.can_close);
        window.set_place(match letters.len() {
            1 => SharedString::new(),
            count => format!("1 of {count}").into(),
        });
        if before != id {
            let (choices, several, own_words, question) = match &first.letter.kind {
                LetterKind::Message { .. } => (Vec::new(), false, false, false),
                LetterKind::Question { choices, several, own_words } => {
                    let choices = choices.iter().map(SharedString::from).collect();
                    (choices, *several, *own_words, true)
                }
            };
            let draft = self.drafts.borrow_mut().remove(&first.letter.id);
            let draft = draft.unwrap_or_else(|| Draft {
                picked: vec![false; choices.len()],
                answer: SharedString::new(),
            });
            window.set_can_send(first.letter.accepts(&answer(&draft.picked, &draft.answer)));
            self.picked.set_vec(draft.picked);
            window.set_answer(draft.answer);
            window.set_choices(list(choices));
            window.set_several(several);
            window.set_own_words(own_words);
            window.set_question(question);
        }
        window.show()
    }

    fn pick(&self, index: usize) {
        let was = self.picked.row_data(index).unwrap_or(false);
        if self.letter.get_several() {
            self.picked.set_row_data(index, !was);
        } else {
            for row in 0..self.picked.row_count() {
                self.picked.set_row_data(row, row == index);
            }
        }
        self.check_answer();
    }

    fn answer(&self) -> Answer {
        let picked: Vec<bool> = self.picked.iter().collect();
        answer(&picked, &self.letter.get_answer())
    }

    fn check_answer(&self) {
        let answer = self.answer();
        let scene = self.scene.borrow();
        let fits = scene.letters.first().is_some_and(|first| first.letter.accepts(&answer));
        self.letter.set_can_send(fits);
    }

    fn dismiss(&self) {
        let closable = self.letter.get_can_close() && !self.letter.get_question();
        if let Some(id) = *self.reading.borrow()
            && closable
        {
            (self.act)(StudentAction::Close(id));
        }
    }
}

fn answer(picked: &[bool], text: &str) -> Answer {
    let choices = picked.iter().enumerate().filter(|(_, picked)| **picked);
    Answer { choices: choices.map(|(index, _)| index as u8).collect(), text: text.trim().into() }
}

fn list<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}
