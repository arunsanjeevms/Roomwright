//! The window in which recordings are watched.

mod playback;
mod reel;
mod voices;

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use jiff::Timestamp;
use rw_media::{Frame, jpeg};
use rw_store::{file_name, save_new};
use slint::{CloseRequestResponse, ComponentHandle, Global, Image, SharedString, Timer, TimerMode};
use tokio::task::spawn_blocking;

pub(crate) use self::playback::time_text;
use self::{
    playback::Playback,
    reel::{News, Reel},
};
use crate::{
    app::{App, TOAST_TIME, list, scheme},
    recording_words::moment,
    ui::{PlayerState, PlayerWindow, Theme},
};

/// How large the window opens, in logical pixels.
const USUAL_SIZE: (f32, f32) = (1040.0, 760.0);
/// How often the recording moves on while it plays.
const TICK: Duration = Duration::from_millis(33);
/// In the order of the window.
const SPEEDS: [(f64, &str); 6] =
    [(0.5, "0.5 ×"), (1.0, "1 ×"), (2.0, "2 ×"), (4.0, "4 ×"), (8.0, "8 ×"), (16.0, "16 ×")];
const USUAL_SPEED: i32 = 1;
/// Into how many parts the timeline is divided.
const PARTS: usize = 160;

/// What to watch, and what is known about it already.
pub struct Reading {
    pub path: PathBuf,
    pub name: Option<String>,
    pub began: Option<i64>,
}

pub struct Player {
    window: PlayerWindow,
    /// A closed window is kept, ready for the next time.
    is_open: Cell<bool>,
    /// Counts the recordings that were opened, so that news about one that is no longer
    /// on show isn't taken for the next one's.
    number: Cell<u32>,
    reel: RefCell<Option<Reel>>,
    reading: RefCell<Option<Reading>>,
    playback: RefCell<Playback>,
    /// The picture that was asked for last.
    asked: Cell<Option<usize>>,
    moved: Cell<Instant>,
    timer: Timer,
    toast_timer: Timer,
}

impl Player {
    pub fn open(app: &Rc<App>) -> Result<Self, slint::PlatformError> {
        let window = PlayerWindow::new()?;
        Theme::get(&window).invoke_choose(scheme(app.console.settings().view.colours));
        window.set_speeds(list(SPEEDS.map(|(_, name)| name.into()).to_vec()));
        window.set_speed(USUAL_SPEED);
        connect(&window, app);
        Ok(Self {
            window,
            is_open: Cell::new(false),
            number: Cell::default(),
            reel: RefCell::default(),
            reading: RefCell::default(),
            playback: RefCell::default(),
            asked: Cell::default(),
            moved: Cell::new(Instant::now()),
            timer: Timer::default(),
            toast_timer: Timer::default(),
        })
    }

    pub fn window(&self) -> PlayerWindow {
        self.window.clone_strong()
    }

    pub fn is_open(&self) -> bool {
        self.is_open.get()
    }

    pub fn is_showing(&self, path: &Path) -> bool {
        self.is_open.get() && self.reading.borrow().as_ref().is_some_and(|it| it.path == path)
    }

    /// Lets go of the file as well.
    pub fn close(&self) {
        self.timer.stop();
        self.reel.take();
        self.reading.take();
        self.number.set(self.number.get() + 1);
        self.playback.take();
        self.asked.set(None);
        self.window.set_picture(Image::default());
        self.window.set_playing(false);
        if self.is_open.replace(false) {
            let _ = self.window.hide();
        }
    }

    /// Puts this recording into the window.
    pub fn watch(&self, app: &App, reading: Reading) -> Result<(), String> {
        let number = self.number.get() + 1;
        self.number.set(number);
        self.timer.stop();
        self.playback.take();
        self.asked.set(None);
        let window = &self.window;
        window.set_state(PlayerState::Opening);
        window.set_problem(SharedString::new());
        window.set_toast(SharedString::new());
        window.set_picture(Image::default());
        window.set_playing(false);
        window.set_unlocking(false);
        window.set_activity(list(Vec::new()));
        self.show_waves(None);
        let file = reading.path.file_name().unwrap_or(reading.path.as_os_str());
        let name = reading.name.clone().unwrap_or_else(|| file.to_string_lossy().into_owned());
        window.set_heading(name.into());
        let mailbox = app.mailbox.clone();
        let tell = move |news| {
            mailbox.post(move |app| {
                app.with_player(|player| {
                    if player.number.get() == number {
                        player.heard(app, news);
                    }
                });
            });
        };
        let (keys, speaker) = (app.console.recording_keys(), app.console.speaker());
        let reel = Reel::open(reading.path.clone(), keys, speaker, tell);
        self.reel.replace(Some(reel.map_err(|error| error.to_string())?));
        self.reading.replace(Some(reading));
        self.describe(app);
        if self.is_open.replace(true) {
            // It may be behind the others, or out of sight.
            (app.around.raise)(window.window());
        } else {
            (app.around.place_window)(window.window(), USUAL_SIZE, None);
            window.show().map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    fn heard(&self, app: &App, news: News) {
        let window = &self.window;
        match news {
            News::Opened(contents) => {
                if let Some(reading) = &mut *self.reading.borrow_mut() {
                    reading.began = reading.began.or(contents.began);
                    if reading.name.is_none() && !contents.title.is_empty() {
                        window.set_heading(contents.title.as_str().into());
                        reading.name = Some(contents.title);
                    }
                }
                let mut playback = Playback::new(contents.times, contents.length);
                playback.toggle();
                window.set_activity(match &contents.waves {
                    None => list(playback.activity(PARTS)),
                    // The voices themselves show more.
                    Some(_) => list(Vec::new()),
                });
                self.show_waves(contents.waves);
                window.set_length(playback.length() as f32 / 1000.0);
                self.playback.replace(playback);
                window.set_state(PlayerState::Ready);
                window.set_unlocking(false);
                self.take_over_how();
                self.describe(app);
                self.follow(app);
                self.show_place(app);
                window.invoke_focus_player();
            }
            News::Locked { was_wrong } => {
                window.set_state(PlayerState::Locked);
                window.set_unlocking(false);
                let problem =
                    if was_wrong { "That isn't the password of this recording." } else { "" };
                window.set_problem(problem.into());
            }
            News::Unlocked(key) => app.remember_key(key),
            News::Failed(reason) => {
                window.set_state(PlayerState::Failed);
                window.set_problem(reason.into());
            }
            News::Picture(pixels) => window.set_picture(Image::from_rgba8(pixels)),
            News::Damaged => self.toast("Part of this recording is damaged and can't be shown"),
            News::Silent(reason) => self.toast(&format!("You can't hear it, because {reason}")),
        }
    }

    /// Shows both voices in place of a picture, or no longer.
    fn show_waves(&self, waves: Option<voices::Waves>) {
        self.window.set_voices(waves.is_some());
        let [teacher, student] = waves.unwrap_or_default();
        self.window.set_teacher_wave(list(teacher));
        self.window.set_student_wave(list(student));
    }

    /// Fills in what the heading says about the recording.
    fn describe(&self, app: &App) {
        let reading = self.reading.borrow();
        let Some(reading) = &*reading else { return };
        let began = reading.began.and_then(|began| Timestamp::from_millisecond(began).ok());
        let day = began.map(|began| moment(began, Timestamp::now(), &app.around.zone));
        let place = reading.path.display().to_string();
        self.window.set_note(day.into_iter().chain([place]).collect::<Vec<_>>().join(" · ").into());
    }

    /// Takes over the speed and whether still times are skipped.
    fn take_over_how(&self) {
        let mut playback = self.playback.borrow_mut();
        let speed = usize::try_from(self.window.get_speed()).ok().and_then(|it| SPEEDS.get(it));
        // Voices sound odd at any other speed.
        let speed = speed.filter(|_| !self.window.get_voices());
        playback.speed = speed.map_or(1.0, |(speed, _)| *speed);
        playback.skips_still = self.window.get_skip_still();
    }

    /// Keeps the timer going exactly while the recording plays.
    fn follow(&self, app: &App) {
        let is_playing = self.playback.borrow().is_playing;
        self.window.set_playing(is_playing);
        if !is_playing {
            return self.timer.stop();
        }
        if self.timer.running() {
            return;
        }
        self.moved.set(Instant::now());
        let mailbox = app.mailbox.clone();
        self.timer.start(TimerMode::Repeated, TICK, move || {
            mailbox.post(|app| app.with_player(|player| player.tick(app)));
        });
    }

    fn tick(&self, app: &App) {
        let now = Instant::now();
        let passed = now - self.moved.replace(now);
        self.playback.borrow_mut().advance(passed);
        self.follow(app);
        self.show_place(app);
    }

    /// Changes where the recording is, and shows it.
    fn change(&self, app: &App, change: impl FnOnce(&mut Playback)) {
        change(&mut self.playback.borrow_mut());
        self.follow(app);
        self.show_place(app);
    }

    fn show_place(&self, app: &App) {
        let playback = self.playback.borrow();
        let (at, index) = (playback.at(), playback.index());
        self.window.set_position(at as f32 / 1000.0);
        let passed = format!("{} of {}", time_text(at), time_text(playback.length()));
        self.window.set_passed(passed.into());
        self.window.set_clock(
            match self.time_of_day(at) {
                Some(time) => {
                    time.to_zoned_datetime(app.around.zone.clone()).strftime("%H:%M:%S").to_string()
                }
                None => String::new(),
            }
            .into(),
        );
        let reel = self.reel.borrow();
        let Some(reel) = &*reel else { return };
        if self.window.get_voices() {
            reel.hear(playback.is_playing.then_some(at));
        } else if self.asked.replace(Some(index)) != Some(index) {
            reel.show(index);
        }
    }

    /// When this was on the student's screen.
    fn time_of_day(&self, at: u64) -> Option<Timestamp> {
        let began = self.reading.borrow().as_ref()?.began?;
        Timestamp::from_millisecond(began.checked_add(i64::try_from(at).ok()?)?).ok()
    }

    fn save_picture(&self, app: &App) {
        let Some(pixels) = self.window.get_picture().to_rgba8() else { return };
        let folder = app.console.settings().view.picture_folder;
        let folder = folder.unwrap_or_else(|| app.around.picture_folder.clone());
        let when = self.time_of_day(self.playback.borrow().at()).unwrap_or_else(Timestamp::now);
        let when = when.to_zoned_datetime(app.around.zone.clone());
        let name = file_name(&self.window.get_heading());
        let path = folder.join(format!("{name} {}.jpg", when.strftime("%Y-%m-%d %H.%M.%S")));
        let save = move || {
            let frame = Frame::from_rgba(pixels.width(), pixels.height(), pixels.as_bytes());
            let picture = frame.and_then(|frame| jpeg::encode(&frame, 92));
            let picture = picture.map_err(|error| error.to_string())?;
            save_new(&path, &picture).map_err(|error| error.to_string())
        };
        let saving = async { spawn_blocking(save).await.map_err(|error| error.to_string()) };
        app.run(saving, |app, saved| {
            app.with_player(|player| {
                player.toast(&match saved.flatten() {
                    Ok(path) => format!("Saved {}", path.display()),
                    Err(reason) => format!("The picture wasn't saved: {reason}"),
                });
            });
        });
    }

    pub fn toast(&self, text: &str) {
        self.window.set_toast(text.into());
        let window = self.window.as_weak();
        self.toast_timer.start(TimerMode::SingleShot, TOAST_TIME, move || {
            if let Some(window) = window.upgrade() {
                window.set_toast(SharedString::new());
            }
        });
    }
}

fn connect(window: &PlayerWindow, app: &Rc<App>) {
    /// `on!(on_name(arguments) => |player, app| what to do)`
    macro_rules! on {
        ($name:ident($($argument:ident),*) => |$player:ident, $app:ident| $body:expr) => {
            window.$name({
                let app = Rc::downgrade(app);
                move |$($argument),*| {
                    if let Some($app) = app.upgrade() {
                        $app.with_player(|$player| $body);
                    }
                }
            });
        };
    }
    on!(on_toggle() => |player, app| player.change(&app, Playback::toggle));
    on!(on_moved() => |player, app| {
        let at = f64::from(player.window.get_position()) * 1000.0;
        player.change(&app, |playback| playback.go_to(at));
    });
    on!(on_jump(seconds) => |player, app| {
        player.change(&app, |playback| playback.jump(f64::from(seconds) * 1000.0));
    });
    on!(on_step(forward) => |player, app| {
        player.change(&app, |playback| playback.step(forward));
    });
    on!(on_how_changed() => |player, _app| player.take_over_how());
    on!(on_save_picture() => |player, app| player.save_picture(&app));
    on!(on_save_copy() => |player, app| {
        let reading = player.reading.borrow();
        if let Some(reading) = &*reading {
            let has_voices = player.window.get_voices();
            app.copy_file(&reading.path, &player.window.get_heading(), has_voices);
        }
    });
    on!(on_unlock(password) => |player, _app| {
        player.window.set_unlocking(true);
        player.window.set_problem(SharedString::new());
        if let Some(reel) = &*player.reel.borrow() {
            reel.unlock(&password);
        }
    });
    window.window().on_close_requested({
        let app = Rc::downgrade(app);
        move || {
            if let Some(app) = app.upgrade() {
                app.with_player(Player::close);
            }
            CloseRequestResponse::HideWindow
        }
    });
}
