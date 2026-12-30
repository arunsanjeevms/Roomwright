//! Shows a [`Scene`] in the student's windows and passes on what they do there.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    rc::{Rc, Weak},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use rw_media::Frame;
use rw_proto::{Answer, LetterKind, MessageId, PowerAction, StreamId};
use rw_student::{
    CameraHere, CameraStage, Deed, News, Password, Received, Refused, Scene, StudentAction,
    TimeLeft, VoiceHere, VoiceStage,
};
use slint::{
    CloseRequestResponse, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer,
    SharedString, VecModel,
};

use crate::{
    shared::{SharedView, View},
    ui::{
        BannerWindow, CallWindow, CameraWindow, EyesUpWindow, LatelyRow, LetterWindow,
        MoreTimeWindow, NoteRow, NotesWindow, PanelWindow, ShareWindow,
    },
    words,
};

/// How long a note about what has just been done stays in the corner, and one that
/// takes longer to read or asks for something.
const NOTE_TIME: SignedDuration = SignedDuration::from_secs(8);
const LONG_NOTE_TIME: SignedDuration = SignedDuration::from_secs(20);
/// How many of them have room there.
const MOST_NOTES: usize = 3;
/// How much the panel remembers.
const MOST_NEWS: usize = 12;
/// When a countdown turns red.
const URGENT: i64 = 10;
/// From so many minutes on, the time left for today stands in the corner.
const TIME_IS_SHORT: u32 = 5;
/// How many more minutes a teacher can give at once.
const AMOUNTS: [u16; 5] = [5, 10, 15, 30, 60];

#[derive(Default)]
struct Newest {
    scene: Option<Scene>,
    view: Option<(StreamId, View)>,
    /// What the student's own camera sees.
    own: Option<SharedPixelBuffer<Rgba8Pixel>>,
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

    /// A picture of the student. It shows only while a teacher sees it too.
    pub fn put_own(&self, picture: &Frame) {
        let mut own = SharedPixelBuffer::new(picture.width, picture.height);
        picture.write_rgba(own.make_mut_bytes());
        self.newest().own = Some(own);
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
    /// A call belongs right below the banner.
    fn call(&self, window: &CallWindow);
    /// A teacher's wish to see the student belongs there too, so many logical pixels
    /// further down. The picture of a camera that is on belongs in the lower left corner,
    /// and in no picture of the screen.
    fn camera(&self, window: &CameraWindow, below: f32);
    /// The notes belong in its lower right corner, above the taskbar.
    fn notes(&self, window: &NotesWindow);
    /// Makes a window cover one monitor.
    fn cover(&self, window: &EyesUpWindow, monitor: usize);
    /// Closes the Start menu and the like, which would lie above such a window.
    fn close_panels(&self);
    /// A shared screen covers the main monitor, or opens beside the student's work.
    fn place_shared(&self, window: &ShareWindow);
    /// Brings it to the front, where it stays if the student can't close it. False
    /// if Windows doesn't know the window yet, right after it has been opened.
    fn raise_shared(&self, window: &ShareWindow) -> bool;
    /// Brings a message in front of a shared screen, wherever it is.
    fn raise_letter(&self, window: &LetterWindow);
    /// Gives a window the keyboard, because somebody has just asked for it. False if
    /// Windows doesn't know it yet, right after it has been opened.
    fn hand_over(&self, window: &MoreTimeWindow) -> bool;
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
    fn call(&self, _window: &CallWindow) {}
    fn camera(&self, _window: &CameraWindow, _below: f32) {}
    fn notes(&self, _window: &NotesWindow) {}
    fn cover(&self, _window: &EyesUpWindow, _monitor: usize) {}
    fn close_panels(&self) {}
    fn place_shared(&self, _window: &ShareWindow) {}
    fn raise_shared(&self, _window: &ShareWindow) -> bool {
        true
    }
    fn raise_letter(&self, _window: &LetterWindow) {}
    fn hand_over(&self, _window: &MoreTimeWindow) -> bool {
        true
    }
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
    call: CallWindow,
    camera: CameraWindow,
    notes: NotesWindow,
    panel: PanelWindow,
    letter: LetterWindow,
    more_time: MoreTimeWindow,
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
    countdown: RefCell<Option<(PowerAction, Timestamp, SignedDuration)>>,
    /// The student doesn't want to see how much time is left.
    time_hidden: Cell<bool>,
    /// The window for more time is new and wants the keyboard.
    is_asking: Cell<bool>,
    /// The last try to get more time that came to nothing.
    refused: RefCell<Option<Refused>>,
    zone: TimeZone,
}

struct Told {
    at: Timestamp,
    /// How long it stays in the corner.
    until: Timestamp,
    note: NoteRow,
}

/// What is about to happen to this PC, whether a teacher wants it or the time for
/// today is up.
struct Countdown {
    action: PowerAction,
    at: Timestamp,
    headline: &'static str,
    advice: String,
    can_extend: bool,
}

impl Countdown {
    /// The one that ends first.
    fn of(scene: &Scene) -> Option<Self> {
        let by_teacher = scene.leaving.as_ref().map(|leaving| {
            let (headline, advice) = words::leaving(leaving.action, &leaving.from);
            let (action, at) = (leaving.action, leaving.at);
            Self { action, at, headline, advice, can_extend: false }
        });
        let by_limit = scene.time.as_ref().and_then(|time| {
            let ending = time.ending.as_ref()?;
            let (headline, advice) = words::time_is_up(ending.action);
            let (action, at, can_extend) = (ending.action, ending.at, time.can_extend);
            Some(Self { action, at, headline, advice, can_extend })
        });
        by_teacher.into_iter().chain(by_limit).min_by_key(|countdown| countdown.at)
    }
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
            call: CallWindow::new()?,
            camera: CameraWindow::new()?,
            notes: NotesWindow::new()?,
            panel: PanelWindow::new()?,
            letter: LetterWindow::new()?,
            more_time: MoreTimeWindow::new()?,
            shared: Rc::new(SharedView::new()?),
            covers: RefCell::default(),
            reading: RefCell::default(),
            picked: Rc::default(),
            drafts: RefCell::default(),
            lately: RefCell::default(),
            countdown: RefCell::default(),
            time_hidden: Cell::default(),
            is_asking: Cell::default(),
            refused: RefCell::default(),
            zone: TimeZone::system(),
        });
        windows.panel.set_pc_name(pc_name.into());
        windows.panel.set_version(env!("CARGO_PKG_VERSION").into());
        windows.letter.set_picked(ModelRc::from(Rc::clone(&windows.picked)));
        let amounts = AMOUNTS.iter().map(|minutes| format!("{minutes} min").into());
        windows.more_time.set_amounts(list(amounts.collect()));
        windows.more_time.set_amount(2);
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
        self.panel.on_more_time(with(Self::ask_for_time));
        self.notes.on_more_time(with(Self::ask_for_time));
        self.notes.on_hide_time(with(|windows| {
            windows.time_hidden.set(true);
            windows.tick();
        }));
        self.more_time.on_give(with(Self::give_time));
        self.more_time.on_dismiss(with(Self::stop_asking));
        let stop = with(Self::stop_asking);
        self.more_time.window().on_close_requested(move || {
            stop();
            CloseRequestResponse::KeepWindowShown
        });
        let act = Rc::clone(&self.act);
        self.shared.connect(
            move |action| act(action),
            with(|windows| windows.shared.save(&*windows.around)),
        );
        self.call.on_accept(with(|windows| (windows.act)(StudentAction::TakeCall)));
        self.call.on_hang_up(with(|windows| (windows.act)(StudentAction::EndCall)));
        self.camera.on_switch_on(with(|windows| (windows.act)(StudentAction::CameraOn)));
        self.camera.on_switch_off(with(|windows| (windows.act)(StudentAction::CameraOff)));
        // None of them has a button for it, but Alt+F4 could reach them.
        self.banner.window().on_close_requested(|| CloseRequestResponse::KeepWindowShown);
        self.call.window().on_close_requested(|| CloseRequestResponse::KeepWindowShown);
        self.camera.window().on_close_requested(|| CloseRequestResponse::KeepWindowShown);
        self.notes.window().on_close_requested(|| CloseRequestResponse::KeepWindowShown);
    }

    /// Shows whatever has come in since the last time.
    pub fn update(&self) {
        let Newest { scene, view, own, news } = std::mem::take(&mut *self.inbox.newest());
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
        if let Some(own) = own.filter(|_| self.camera.get_on()) {
            self.camera.set_picture(Image::from_rgba8(own));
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
        if news.iter().any(|news| matches!(news.deed, Deed::GaveTime(_))) {
            self.stop_asking();
        }
        let at = Timestamp::now();
        let mut lately = self.lately.borrow_mut();
        for news in &news {
            let (kind, text) = words::news(news);
            let time = if words::takes_longer(&news.deed) { LONG_NOTE_TIME } else { NOTE_TIME };
            let told = Told { at, until: at + time, note: NoteRow { kind, text: text.into() } };
            // Somebody who tries the same thing again and again needn't read it as often.
            if lately.front().is_some_and(|last| last.note == told.note) {
                lately.pop_front();
            }
            lately.push_front(told);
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
        match self.draw_notes(&self.scene.borrow(), now) {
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
        if scene.eyes_up.is_some() || self.shared.covers_everything() {
            self.around.close_panels();
        }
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
        if self.call.window().is_visible() {
            self.around.call(&self.call);
        }
        if self.camera.window().is_visible() {
            self.place_camera();
        }
        if self.notes.window().is_visible() {
            self.around.notes(&self.notes);
        }
        if self.is_asking.get() && self.around.hand_over(&self.more_time) {
            self.is_asking.set(false);
        }
    }

    pub fn raise_hand(&self, up: bool) {
        (self.act)(StudentAction::RaiseHand(up));
    }

    pub fn is_hand_up(&self) -> bool {
        self.scene.borrow().hand_up
    }

    pub fn summary(&self) -> String {
        words::summary(&self.scene.borrow())
    }

    pub fn panel(&self) -> &PanelWindow {
        &self.panel
    }

    pub fn banner(&self) -> &BannerWindow {
        &self.banner
    }

    pub fn call(&self) -> &CallWindow {
        &self.call
    }

    pub fn camera(&self) -> &CameraWindow {
        &self.camera
    }

    pub fn notes(&self) -> &NotesWindow {
        &self.notes
    }

    pub fn letter(&self) -> &LetterWindow {
        &self.letter
    }

    pub fn more_time(&self) -> &MoreTimeWindow {
        &self.more_time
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
        self.panel.set_viewers(list(words::viewers(scene)));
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
        self.draw_call(scene.voice.as_ref())?;
        self.draw_camera(scene.camera.as_ref())?;
        let limits = scene.sound.iter().map(|limit| words::sound(limit).into());
        self.panel.set_limits(list(limits.collect()));
        let notes = scene.notes.as_ref();
        self.panel.set_notes(notes.map(words::notes).unwrap_or_default().into());
        let noted = notes.map(|notes| words::noted(&notes.settings)).unwrap_or_default();
        self.panel.set_note_lines(list(noted.into_iter().map(SharedString::from).collect()));
        self.draw_rules(scene);
        self.draw_notes(scene, Timestamp::now())?;
        Ok(())
    }

    /// Whether to talk with a teacher is up to the student, and so is when to stop.
    fn draw_call(&self, voice: Option<&VoiceHere>) -> Result<(), slint::PlatformError> {
        let window = &self.call;
        let Some(voice) = voice.filter(|voice| voice.stage != VoiceStage::Speech) else {
            return window.hide();
        };
        window.set_from(voice.from.as_str().into());
        window.set_talking(voice.stage == VoiceStage::Talking);
        window.set_recorded(voice.is_recorded);
        window.show()?;
        self.around.call(window);
        Ok(())
    }

    /// The same goes for being seen.
    fn draw_camera(&self, camera: Option<&CameraHere>) -> Result<(), slint::PlatformError> {
        let window = &self.camera;
        let is_on = camera.is_some_and(|camera| camera.stage == CameraStage::On);
        if !is_on {
            window.set_picture(Image::default());
        }
        let Some(camera) = camera else {
            window.set_on(false);
            return window.hide();
        };
        window.set_from(camera.from.as_str().into());
        window.set_trouble(camera.trouble.clone().unwrap_or_default().into());
        window.set_on(is_on);
        window.show()?;
        self.place_camera();
        Ok(())
    }

    fn place_camera(&self) {
        let call = self.call.window().is_visible().then(|| self.call.get_wanted_height() + 8.0);
        self.around.camera(&self.camera, call.unwrap_or_default());
    }

    fn draw_rules(&self, scene: &Scene) {
        let panel = &self.panel;
        let now = Timestamp::now();
        let rules = scene.rules.as_ref();
        let (name, note) =
            rules.map(|rules| words::rules(rules, now, &self.zone)).unwrap_or_default();
        panel.set_rules(name.into());
        panel.set_rules_note(note.into());
        let lines = rules.iter().flat_map(|rules| &rules.lines).map(SharedString::from);
        panel.set_rule_lines(list(lines.collect()));

        let time = scene.time.as_ref();
        panel.set_time_left(time.map(words::time_left).unwrap_or_default().into());
        let can_extend = time.is_some_and(|time| time.can_extend);
        panel.set_can_extend(can_extend);
        if !can_extend {
            self.stop_asking();
        }
        let refused = time.and_then(|time| time.refused.clone());
        let before = self.refused.replace(refused.clone());
        if let Some(refused) = refused.filter(|refused| Some(refused) != before.as_ref())
            && self.more_time.get_busy()
        {
            self.more_time.set_busy(false);
            self.more_time.set_problem(refused.reason.into());
            self.more_time.invoke_start_typing();
        }
    }

    /// Opens the window where a teacher who is here can give more time.
    fn ask_for_time(&self) {
        let window = &self.more_time;
        window.set_password(SharedString::new());
        window.set_problem(SharedString::new());
        window.set_busy(false);
        if let Err(error) = window.show() {
            tracing::error!(%error, "the window for more time could not be shown");
            return;
        }
        window.invoke_start_typing();
        self.is_asking.set(true);
        self.has_drawn();
    }

    fn give_time(&self) {
        let window = &self.more_time;
        let password = window.get_password();
        if password.is_empty() || window.get_busy() {
            return;
        }
        // Nobody who comes here afterwards should find it.
        window.set_password(SharedString::new());
        window.set_problem(SharedString::new());
        window.set_busy(true);
        let amount = usize::try_from(window.get_amount()).unwrap_or(0);
        let minutes = AMOUNTS[amount.min(AMOUNTS.len() - 1)];
        let password = Password(password.into());
        (self.act)(StudentAction::MoreTime { password, minutes });
    }

    fn stop_asking(&self) {
        self.is_asking.set(false);
        self.more_time.set_password(SharedString::new());
        if let Err(error) = self.more_time.hide() {
            tracing::error!(%error, "the window for more time could not be closed");
        }
    }

    /// What is left for today, if it is so little that the student should keep an eye
    /// on it.
    fn short_time<'a>(&self, scene: &'a Scene) -> Option<&'a TimeLeft> {
        let is_short = |time: &&TimeLeft| time.ending.is_none() && time.minutes <= TIME_IS_SHORT;
        let time = scene.time.as_ref().filter(is_short);
        if time.is_none() {
            self.time_hidden.set(false);
        }
        time.filter(|_| !self.time_hidden.get())
    }

    /// Shows how much is left of a countdown and of today's time, and what was done
    /// here a moment ago. Returns whether the window now needs another place.
    fn draw_notes(&self, scene: &Scene, now: Timestamp) -> Result<bool, slint::PlatformError> {
        let window = &self.notes;
        let parts = || {
            let is_leaving = !window.get_leaving().is_empty();
            (is_leaving, !window.get_time_left().is_empty(), window.get_can_extend())
        };
        let before = parts();
        let short = self.short_time(scene);
        window.set_time_left(short.map(words::time_left).unwrap_or_default().into());
        let countdown = Countdown::of(scene);
        window.set_can_extend(match &countdown {
            Some(countdown) => countdown.can_extend,
            None => short.is_some_and(|time| time.can_extend),
        });
        match countdown {
            Some(Countdown { action, at, headline, advice, .. }) => {
                let left = at.duration_since(now).max(SignedDuration::ZERO);
                let mut countdown = self.countdown.borrow_mut();
                let known = countdown.as_ref().filter(|known| (known.0, known.1) == (action, at));
                let whole = known.map_or(left, |(_, _, whole)| *whole);
                *countdown = Some((action, at, whole));
                // A second that has begun counts, or the last one would show as 0:00.
                let seconds = left.as_millis().div_euclid(1000) as i64
                    + i64::from(left.as_millis() % 1000 > 0);
                let is_ending = seconds == 0 && action.ends_programs();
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
        let mut notes: Vec<NoteRow> = lately
            .iter()
            .filter(|told| now < told.until)
            .take(MOST_NOTES)
            .map(|told| told.note.clone())
            .collect();
        // The newest one stands at the bottom, where the eye comes from.
        notes.reverse();
        let has_new_notes = !window.get_notes().iter().eq(notes.iter().cloned());
        let has_changed = has_new_notes || parts() != before;
        let (is_leaving, is_short, _) = parts();
        let is_needed = is_leaving || is_short || !notes.is_empty();
        if has_new_notes {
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
