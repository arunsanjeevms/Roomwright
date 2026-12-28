//! Shows a [`Scene`] in the student's windows and passes on what they do there.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::{Rc, Weak},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use rw_proto::{Answer, LetterKind, MessageId, StreamId};
use rw_student::{Leaving, News, Received, Scene, StudentAction};
use slint::{
    CloseRequestResponse, ComponentHandle, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer,
    SharedString, VecModel,
};

use crate::{
    shared::{SharedView, View},
    ui::{
        BannerWindow, EyesUpWindow, LatelyRow, LetterWindow, NoteRow, NotesWindow, PanelWindow,
        ShareWindow,
    },
    words,
};

/// How long a note about what has just been done stays in the corner.
const NOTE_TIME: SignedDuration = SignedDuration::from_secs(8);
/// How many of them have room there.
const MOST_NOTES: usize = 3;
/// How much the panel remembers.
const MOST_NEWS: usize = 12;
/// When a countdown turns red.
const URGENT: i64 = 10;

#[derive(Default)]
struct Newest {
    scene: Option<Scene>,
    view: Option<(StreamId, View)>,
    news: Vec<News>,
}

/// Carries the newest scene, and the newest picture of a shared screen, to the
/// interface thread. Older ones are skipped, but no news is.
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

    pub fn tell(&self, news: News) {
        self.newest().news.push(news);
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
    /// The notes belong in its lower right corner, above the taskbar.
    fn notes(&self, window: &NotesWindow);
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
    fn notes(&self, _window: &NotesWindow) {}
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
    notes: NotesWindow,
    panel: PanelWindow,
    letter: LetterWindow,
    shared: Rc<SharedView>,
    covers: RefCell<Vec<EyesUpWindow>>,
    /// The message on show and what is ticked in it.
    reading: RefCell<Option<MessageId>>,
    picked: Rc<VecModel<bool>>,
    /// Half-finished answers to questions that a message pushed aside.
    drafts: RefCell<HashMap<MessageId, Draft>>,
    /// What was done here lately, the newest first.
    lately: RefCell<VecDeque<Told>>,
    /// How long the countdown was when it appeared here.
    countdown: RefCell<Option<(Leaving, SignedDuration)>>,
    zone: TimeZone,
}

struct Told {
    at: Timestamp,
    note: NoteRow,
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
            notes: NotesWindow::new()?,
            panel: PanelWindow::new()?,
            letter: LetterWindow::new()?,
            shared: Rc::new(SharedView::new()?),
            covers: RefCell::default(),
            reading: RefCell::default(),
            picked: Rc::default(),
            drafts: RefCell::default(),
            lately: RefCell::default(),
            countdown: RefCell::default(),
            zone: TimeZone::system(),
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
        // Neither has a button for it, but Alt+F4 could reach them.
        self.banner.window().on_close_requested(|| CloseRequestResponse::KeepWindowShown);
        self.notes.window().on_close_requested(|| CloseRequestResponse::KeepWindowShown);
    }

    /// Shows whatever has come in since the last time.
    pub fn update(&self) {
        let Newest { scene, view, news } = std::mem::take(&mut *self.inbox.newest());
        let has_news = !news.is_empty();
        self.remember(news);
        if let Some(scene) = scene
            && scene != *self.scene.borrow()
        {
            self.draw(&scene);
            *self.scene.borrow_mut() = scene;
            self.has_drawn();
        } else if has_news {
            self.tick();
        }
        if let Some((stream, view)) = view {
            self.shared.show(stream, view);
        }
    }

    fn has_drawn(&self) {
        if let Some(on_drawn) = &*self.on_drawn.borrow() {
            on_drawn(self);
        }
    }

    fn remember(&self, news: Vec<News>) {
        if news.is_empty() {
            return;
        }
        let at = Timestamp::now();
        let mut lately = self.lately.borrow_mut();
        for news in &news {
            let (kind, text) = words::news(news);
            lately.push_front(Told { at, note: NoteRow { kind, text: text.into() } });
        }
        lately.truncate(MOST_NEWS);
        let rows = lately.iter().map(|told| {
            let time = told.at.to_zoned_datetime(self.zone.clone()).strftime("%H:%M").to_string();
            LatelyRow { time: time.into(), text: told.note.text.clone() }
        });
        self.panel.set_lately(list(rows.collect()));
    }

    /// Lets a countdown go on and old notes disappear. Call it twice a second or
    /// so.
    pub fn tick(&self) {
        self.tick_at(Timestamp::now());
    }

    /// Shows what is right at another time than now.
    pub fn tick_at(&self, now: Timestamp) {
        match self.draw_notes(self.scene.borrow().leaving.as_ref(), now) {
            Ok(false) => {}
            Ok(true) => self.has_drawn(),
            Err(error) => tracing::error!(%error, "a note could not be shown"),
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
        if self.notes.window().is_visible() {
            self.around.notes(&self.notes);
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

    pub fn notes(&self) -> &NotesWindow {
        &self.notes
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
        let limits = scene.sound.iter().map(|limit| words::sound(limit).into());
        self.panel.set_limits(list(limits.collect()));
        self.draw_notes(scene.leaving.as_ref(), Timestamp::now())?;
        Ok(())
    }

    /// Shows how much is left of a countdown, and what was done here a moment ago.
    /// Returns whether the window now needs another place.
    fn draw_notes(
        &self,
        leaving: Option<&Leaving>,
        now: Timestamp,
    ) -> Result<bool, slint::PlatformError> {
        let window = &self.notes;
        let was_leaving = !window.get_leaving().is_empty();
        match leaving {
            Some(leaving) => {
                let left = leaving.at.duration_since(now).max(SignedDuration::ZERO);
                let mut countdown = self.countdown.borrow_mut();
                let is_known = countdown.as_ref().is_some_and(|(known, _)| known == leaving);
                if !is_known {
                    *countdown = Some((leaving.clone(), left));
                }
                let whole = countdown.as_ref().map_or(left, |(_, whole)| *whole);
                // A second that has begun counts, or the last one would show as 0:00.
                let seconds = left.as_millis().div_euclid(1000) as i64
                    + i64::from(left.as_millis() % 1000 > 0);
                let (headline, advice) = words::leaving(leaving.action, &leaving.from);
                let is_ending = seconds == 0 && leaving.action.ends_programs();
                window.set_leaving(headline.into());
                window.set_advice(if is_ending {
                    words::WINDING_DOWN.into()
                } else {
                    advice.into()
                });
                window.set_urgent(seconds <= URGENT);
                window.set_share(left.as_secs_f32() / whole.as_secs_f32().max(0.001));
                window.set_remaining(match seconds {
                    0 => SharedString::new(),
                    seconds => format!("{}:{:02}", seconds / 60, seconds % 60).into(),
                });
            }
            None => {
                *self.countdown.borrow_mut() = None;
                window.set_leaving(SharedString::new());
            }
        }

        let lately = self.lately.borrow();
        let is_new = |told: &&Told| now.duration_since(told.at) < NOTE_TIME;
        let mut notes: Vec<NoteRow> = lately
            .iter()
            .take_while(is_new)
            .take(MOST_NOTES)
            .map(|told| told.note.clone())
            .collect();
        // The newest one stands at the bottom, where the eye comes from.
        notes.reverse();
        let before: Vec<NoteRow> = window.get_notes().iter().collect();
        let has_changed = notes != before || was_leaving != leaving.is_some();
        let is_needed = leaving.is_some() || !notes.is_empty();
        if notes != before {
            window.set_notes(list(notes));
        }
        if !is_needed {
            window.hide()?;
        } else if has_changed || !window.window().is_visible() {
            window.show()?;
            self.around.notes(window);
        }
        Ok(has_changed && is_needed)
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
