//! The real PC behind the desk.

use std::sync::{Mutex, MutexGuard, PoisonError};

use rw_media::{CaptureError, DesktopSource, ScreenSource, TestPattern, monitors};
use rw_proto::{InputEvent, KeyStep, MediaPacket, MonitorChoice, ScreenState, StudentStatus};
use rw_student::{AskAgain, Platform, Player, Scene, SimulatedPc};
use rw_win::{
    WinError, clipboard,
    input::{self, Injector, InputLock},
    system::{self, AppWatcher},
};

use crate::SceneInbox;

/// How much of this PC is real.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Practice {
    /// Whatever would disturb the person at this PC is only logged: locking,
    /// remote input and changes to the clipboard.
    pub careful: bool,
    /// Shows a made-up screen, program and user instead of the real ones.
    pub test_picture: bool,
}

struct Facts {
    screen: DesktopSource,
    apps: AppWatcher,
}

pub struct RealPc {
    windows: SceneInbox,
    user: Option<String>,
    facts: Mutex<Facts>,
    lock: Mutex<Option<InputLock>>,
    injector: Mutex<Injector>,
    /// Decodes a shared screen, for as long as there is one.
    player: Mutex<Option<Player>>,
    /// Takes whatever must not reach this PC during practice.
    stand_in: Option<SimulatedPc>,
    test_picture: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn in_words(error: &WinError) -> String {
    tracing::warn!(%error, "Windows refused");
    error.to_string()
}

impl RealPc {
    pub fn new(practice: Practice, windows: SceneInbox) -> Self {
        Self {
            windows,
            user: system::user_name().ok(),
            facts: Mutex::new(Facts { screen: DesktopSource::new(), apps: AppWatcher::default() }),
            lock: Mutex::default(),
            injector: Mutex::default(),
            player: Mutex::default(),
            stand_in: (practice.careful || practice.test_picture).then(|| SimulatedPc::new(1)),
            test_picture: practice.test_picture,
        }
    }
}

impl Platform for RealPc {
    fn open_screen(&self) -> Result<Box<dyn ScreenSource>, CaptureError> {
        Ok(if self.test_picture {
            Box::new(TestPattern::new(1, 1280, 720))
        } else {
            Box::new(DesktopSource::new())
        })
    }

    fn status(&self) -> StudentStatus {
        if self.test_picture
            && let Some(stand_in) = &self.stand_in
        {
            return stand_in.status();
        }
        let mut facts = lock(&self.facts);
        let screen = facts.screen.state();
        let is_live = screen == ScreenState::Live;
        StudentStatus {
            user: self.user.clone(),
            active_app: if is_live { facts.apps.in_front() } else { None },
            idle_seconds: system::idle_time().as_secs().try_into().unwrap_or(u32::MAX),
            screen,
            monitors: monitors().unwrap_or_default(),
            ..StudentStatus::default()
        }
    }

    fn show(&self, scene: &Scene) {
        if scene.shared.is_none() {
            // It holds on to a whole picture, and perhaps a video.
            *lock(&self.player) = None;
        }
        self.windows.put(scene.clone());
    }

    fn show_shared(&self, packet: MediaPacket, again: &AskAgain) {
        let mut player = lock(&self.player);
        if player.is_none() {
            let windows = self.windows.clone();
            let started =
                Player::start(move |stream, showing| windows.put_view(stream, showing.into()));
            match started {
                Ok(started) => *player = Some(started),
                Err(error) => tracing::error!(%error, "a shared screen can't be shown"),
            }
        }
        if let Some(player) = &*player {
            player.play(packet, again.clone());
        }
    }

    fn lock_input(&self, locked: bool) -> Result<(), String> {
        tracing::info!(locked, practice = self.stand_in.is_some(), "keyboard and mouse");
        if let Some(stand_in) = &self.stand_in {
            return stand_in.lock_input(locked);
        }
        let mut held = lock(&self.lock);
        if !locked {
            *held = None;
        } else if held.is_none() {
            *held = Some(InputLock::engage().map_err(|error| in_words(&error))?);
        }
        Ok(())
    }

    fn input(&self, event: InputEvent, monitor: MonitorChoice) {
        if let Some(stand_in) = &self.stand_in {
            tracing::debug!(?event, "input while practising");
            return stand_in.input(event, monitor);
        }
        let monitors = monitors().unwrap_or_default();
        if let Err(error) = lock(&self.injector).apply(event, monitor, &monitors) {
            // Windows shields programs that run with more rights than this one.
            tracing::debug!(%error, "input could not be passed on");
        }
    }

    fn press_keys(&self, steps: &[KeyStep]) -> Result<(), String> {
        tracing::info!(steps = steps.len(), practice = self.stand_in.is_some(), "keys");
        match &self.stand_in {
            Some(stand_in) => stand_in.press_keys(steps),
            None => input::press_keys(steps).map_err(|error| in_words(&error)),
        }
    }

    fn clipboard(&self) -> Result<String, String> {
        match &self.stand_in {
            Some(stand_in) => stand_in.clipboard(),
            None => clipboard::text().map_err(|error| in_words(&error)),
        }
    }

    fn set_clipboard(&self, text: &str) -> Result<(), String> {
        match &self.stand_in {
            Some(stand_in) => stand_in.set_clipboard(text),
            None => clipboard::set_text(text).map_err(|error| in_words(&error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything here is also what an agent does on the PC where it's developed,
    /// so nothing may get through.
    #[test]
    fn nothing_gets_through_while_practising() {
        let practice = Practice { careful: true, test_picture: true };
        let pc = RealPc::new(practice, SceneInbox::new(|| ()));
        pc.lock_input(true).unwrap();
        assert!(lock(&pc.lock).is_none());
        pc.input(InputEvent::Text('a'), MonitorChoice::Primary);
        pc.press_keys(&[KeyStep::Text("hello".into())]).unwrap();
        pc.set_clipboard("copied").unwrap();
        assert_eq!(pc.clipboard().unwrap(), "copied");
        assert_eq!(pc.status().user.as_deref(), Some("student1"));
        let stand_in = pc.stand_in.as_ref().unwrap();
        assert!(stand_in.is_locked());
        assert_eq!(stand_in.pressed().len(), 2);
    }

    #[test]
    fn the_real_status_knows_the_user_and_monitors() {
        let pc = RealPc::new(Practice::default(), SceneInbox::new(|| ()));
        let status = pc.status();
        assert!(status.user.is_some_and(|user| !user.is_empty()));
        assert!(!status.locked && !status.eyes_up);
    }
}
