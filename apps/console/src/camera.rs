//! Seeing students through their own cameras, once they have switched them on.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use rw_console::{CameraEnd, CameraStage, CameraState};
use rw_proto::PublicKey;
use slint::{Image, Timer, TimerMode};

use crate::{
    app::{App, on},
    pictures::Shown,
    room::Room,
    ui::{CameraLook, CamerasView},
    voice::Told,
};

/// A whole class answers within a few seconds. What comes together is told as one.
const PAUSE: Duration = Duration::from_millis(800);

#[derive(Default)]
pub(crate) struct CameraWork {
    /// What everyone's camera showed last.
    faces: RefCell<HashMap<PublicKey, Image>>,
    /// Who isn't seen any more, or never was, and hasn't been told of yet.
    ended: RefCell<Vec<(PublicKey, CameraEnd)>>,
    timer: Timer,
}

impl App {
    pub(crate) fn connect_cameras(self: &Rc<Self>) {
        on!(self, on_toggle_cameras() => |app| {
            let audience = app.room.borrow().audience();
            app.toggle_cameras_of(&audience);
        });
        on!(self, on_stop_cameras() => |app| {
            let everyone: Vec<PublicKey> = app.console.cameras().into_keys().collect();
            app.console.stop_cameras(&everyone);
        });
    }

    /// Asks these students, or leaves those alone who have been asked already.
    pub(crate) fn toggle_cameras_of(&self, pcs: &[PublicKey]) {
        let known = self.console.cameras();
        let seen: Vec<PublicKey> =
            pcs.iter().filter(|pc| known.contains_key(pc)).copied().collect();
        if !seen.is_empty() {
            return self.console.stop_cameras(&seen);
        }
        let allowed: Vec<PublicKey> = pcs.iter().filter(|pc| self.may_see(pc)).copied().collect();
        self.console.ask_for_cameras(&allowed);
    }

    /// Whether this PC lets its student be asked.
    pub(crate) fn may_see(&self, pc: &PublicKey) -> bool {
        self.console.capabilities(pc).is_some_and(|can| can.camera)
    }

    pub(crate) fn camera_of(&self, pc: &PublicKey) -> Option<CameraState> {
        self.console.cameras().remove(pc)
    }

    pub(crate) fn face(&self, pc: &PublicKey) -> Image {
        self.cameras.faces.borrow().get(pc).cloned().unwrap_or_default()
    }

    /// Takes in a picture of a student. Returns whether there was one.
    pub(crate) fn show_face(&self, pc: PublicKey, shown: Shown) -> bool {
        // One may still have been on its way when the camera went off.
        let is_on = || self.camera_of(&pc).is_some_and(|camera| is_on(&camera));
        let Some(picture) = shown.picture.filter(|_| is_on()) else { return false };
        self.cameras.faces.borrow_mut().insert(pc, Image::from_rgba8(picture));
        true
    }

    /// Somebody has been asked, is seen now or no longer is.
    pub(crate) fn cameras_changed(&self) {
        let cameras = self.console.cameras();
        self.cameras.faces.borrow_mut().retain(|pc, _| cameras.get(pc).is_some_and(is_on));
        let looks = cameras.iter().map(|(pc, camera)| (*pc, look(camera)));
        self.room.borrow_mut().set_cameras(&looks.collect());
        self.redraw();
    }

    pub(crate) fn camera_ended(&self, pc: PublicKey, why: CameraEnd) {
        self.cameras.ended.borrow_mut().push((pc, why));
        if self.cameras.timer.running() {
            return;
        }
        let mailbox = self.mailbox.clone();
        self.cameras.timer.start(TimerMode::SingleShot, PAUSE, move || {
            mailbox.post(|app| {
                let ended = app.cameras.ended.take();
                let named: Vec<(String, CameraEnd)> = {
                    let room = app.room.borrow();
                    ended.into_iter().map(|(pc, why)| (room.label(&pc), why)).collect()
                };
                app.toast(&ends_in_words(&named));
            });
        });
    }

    /// Fills in whom the teacher sees.
    pub(crate) fn show_cameras(&self, room: &Room) {
        let mut cameras: Vec<(String, CameraState)> =
            self.console.cameras().into_iter().map(|(pc, it)| (room.label(&pc), it)).collect();
        cameras.sort_by(|(one, _), (other, _)| one.cmp(other));
        let told = cameras_in_words(&cameras);
        let seen = cameras.iter().any(|(_, camera)| is_on(camera));
        if cameras.is_empty() {
            self.window.set_faces_first(false);
        }
        self.window.set_cameras(CamerasView {
            on: !cameras.is_empty(),
            seen,
            warns: told.warns,
            text: told.words.join(" · ").into(),
        });
        let may_ask = room.everyone().any(|pc| self.may_see(&pc));
        self.window.set_has_cameras(may_ask || !cameras.is_empty());
    }
}

fn is_on(camera: &CameraState) -> bool {
    matches!(camera.stage, CameraStage::On { .. })
}

pub(crate) fn look(camera: &CameraState) -> CameraLook {
    match (&camera.stage, &camera.trouble) {
        (CameraStage::Asked, _) => CameraLook::Asked,
        (CameraStage::On { .. }, None) => CameraLook::Seen,
        (CameraStage::On { .. }, Some(_)) => CameraLook::Broken,
    }
}

/// What the bar says.
fn cameras_in_words(cameras: &[(String, CameraState)]) -> Told {
    let of = |wanted: CameraLook| -> Vec<&(String, CameraState)> {
        cameras.iter().filter(|(_, camera)| look(camera) == wanted).collect()
    };
    let (seen, asked, broken) =
        (of(CameraLook::Seen), of(CameraLook::Asked), of(CameraLook::Broken));
    let mut told = Told::default();
    match seen.as_slice() {
        [] => {}
        [(only, _)] => told.say(format!("You see {only}")),
        many => told.say(format!("You see {} students", many.len())),
    }
    match broken.as_slice() {
        [] => {}
        [(only, camera)] => {
            let reason = camera.trouble.as_deref().unwrap_or_default();
            told.warn(format!("Nothing comes from {only}: {}", reason.trim_end_matches('.')));
        }
        many => told.warn(format!("{} cameras show nothing", many.len())),
    }
    let nobody_yet = told.words.is_empty();
    match asked.as_slice() {
        [] => {}
        [(only, _)] if nobody_yet => {
            told.say(format!("{only} has been asked to switch their camera on"));
        }
        many if nobody_yet => {
            told.say(format!("{} students have been asked to switch their cameras on", many.len()));
        }
        [(only, _)] => told.say(format!("{only} hasn't answered yet")),
        many => told.say(format!("{} haven't answered yet", many.len())),
    }
    told
}

/// How it went for students who can't be seen, or no longer.
fn ends_in_words(ended: &[(String, CameraEnd)]) -> String {
    let kinds: [fn(&CameraEnd) -> bool; 7] = [
        |why| *why == CameraEnd::Declined,
        |why| *why == CameraEnd::NoAnswer,
        |why| *why == CameraEnd::SwitchedOff,
        |why| *why == CameraEnd::NotFree,
        |why| *why == CameraEnd::SignedOut,
        |why| *why == CameraEnd::Lost,
        |why| matches!(why, CameraEnd::Refused(_)),
    ];
    let told = kinds.iter().filter_map(|is_kind| {
        let of_kind: Vec<_> = ended.iter().filter(|(_, why)| is_kind(why)).collect();
        match of_kind.as_slice() {
            [] => None,
            [(name, why)] => Some(end_in_words(name, why)),
            [(_, why), ..] => Some(ends_of_a_kind(of_kind.len(), why)),
        }
    });
    told.collect::<Vec<_>>().join(" · ")
}

fn end_in_words(name: &str, why: &CameraEnd) -> String {
    match why {
        CameraEnd::Declined => format!("{name} left the camera off"),
        CameraEnd::NoAnswer => format!("{name} didn't answer, so the camera stayed off"),
        CameraEnd::SwitchedOff => format!("{name} has switched the camera off"),
        CameraEnd::NotFree => {
            format!("{name}'s camera is off, because their mouse and keyboard aren't free")
        }
        CameraEnd::SignedOut => format!("{name} has signed out, so the camera is off"),
        CameraEnd::Lost => format!("The connection to {name} was lost, so the camera is off"),
        CameraEnd::Refused(reason) => {
            format!("You can't see {name}: {}", reason.trim_end_matches('.'))
        }
    }
}

fn ends_of_a_kind(count: usize, why: &CameraEnd) -> String {
    match why {
        CameraEnd::Declined => format!("{count} students left their cameras off"),
        CameraEnd::NoAnswer => format!("{count} students didn't answer"),
        CameraEnd::SwitchedOff => format!("{count} students have switched their cameras off"),
        CameraEnd::NotFree => {
            format!("{count} cameras are off, because mouse and keyboard aren't free there")
        }
        CameraEnd::SignedOut => format!("{count} students have signed out"),
        CameraEnd::Lost => format!("{count} connections were lost"),
        CameraEnd::Refused(_) => format!("{count} students can't be seen from here"),
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;

    fn camera_on() -> CameraStage {
        CameraStage::On { since: Timestamp::UNIX_EPOCH }
    }

    fn camera(name: &str, stage: CameraStage, trouble: Option<&str>) -> (String, CameraState) {
        (name.to_owned(), CameraState { stage, trouble: trouble.map(str::to_owned) })
    }

    #[test]
    fn the_bar_says_whom_the_teacher_sees_and_who_has_not_answered() {
        let on = |name| camera(name, camera_on(), None);
        let asked = |name| camera(name, CameraStage::Asked, None);
        let broken = |name| camera(name, camera_on(), Some("another program is using the camera."));
        let say = |cameras: &[(String, CameraState)]| {
            let told = cameras_in_words(cameras);
            (told.words.join(" · "), told.warns)
        };
        let fine = |text: &str| (text.to_owned(), false);
        assert_eq!(say(&[asked("Priya")]), fine("Priya has been asked to switch their camera on"));
        assert_eq!(
            say(&[asked("Priya"), asked("Dev")]),
            fine("2 students have been asked to switch their cameras on")
        );
        assert_eq!(say(&[on("Priya")]), fine("You see Priya"));
        assert_eq!(
            say(&[on("Priya"), on("Dev"), asked("Zoe")]),
            fine("You see 2 students · Zoe hasn't answered yet")
        );
        let text = "You see Priya · Nothing comes from Dev: another program is using the camera · \
                    2 haven't answered yet";
        assert_eq!(
            say(&[on("Priya"), broken("Dev"), asked("Zoe"), asked("Leo")]),
            (text.to_owned(), true)
        );
        assert_eq!(say(&[broken("Priya"), broken("Dev")]), ("2 cameras show nothing".into(), true));
    }

    #[test]
    fn what_ends_together_is_told_together() {
        let say = |ended: &[(&str, CameraEnd)]| {
            let ended: Vec<_> =
                ended.iter().map(|(name, why)| ((*name).to_owned(), why.clone())).collect();
            ends_in_words(&ended)
        };
        assert_eq!(say(&[("Hugo", CameraEnd::Declined)]), "Hugo left the camera off");
        let refused = || CameraEnd::Refused("this PC has no camera".into());
        assert_eq!(
            say(&[
                ("Sam", refused()),
                ("Hugo", CameraEnd::Declined),
                ("Leo", CameraEnd::NoAnswer),
                ("Zoe", CameraEnd::Declined),
            ]),
            "2 students left their cameras off · Leo didn't answer, so the camera stayed off · \
             You can't see Sam: this PC has no camera"
        );
        assert_eq!(
            say(&[("Sam", refused()), ("Dev", refused())]),
            "2 students can't be seen from here"
        );
    }
}
