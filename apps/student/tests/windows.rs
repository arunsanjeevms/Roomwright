//! Uses the student's windows the way a student does, drawn off-screen.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use i_slint_backend_testing::ElementHandle;
use roomwright_student::{
    Placement, SceneInbox, StudentWindows,
    ui::{BannerKind, BannerWindow, EyesUpWindow},
};
use rw_proto::{Answer, Letter, LetterKind, MessageId};
use rw_student::{EyesUp, Received, Scene, StudentAction};
use rw_ui::offscreen::Stage;
use slint::{ComponentHandle, Model};

/// Monitors that nobody can see, and what was placed on them.
struct NoScreen {
    monitors: Rc<Cell<usize>>,
    placed: Rc<RefCell<Vec<String>>>,
}

impl Placement for NoScreen {
    fn monitors(&self) -> usize {
        self.monitors.get()
    }

    fn banner(&self, _window: &BannerWindow) {
        self.placed.borrow_mut().push("banner".into());
    }

    fn cover(&self, _window: &EyesUpWindow, monitor: usize) {
        self.placed.borrow_mut().push(format!("cover {monitor}"));
    }
}

struct Pupil {
    stage: Stage,
    inbox: SceneInbox,
    windows: Rc<StudentWindows>,
    done: Rc<RefCell<Vec<StudentAction>>>,
    monitors: Rc<Cell<usize>>,
    placed: Rc<RefCell<Vec<String>>>,
}

impl Pupil {
    fn new() -> Self {
        let stage = Stage::set_up().unwrap();
        let inbox = SceneInbox::new(|| ());
        let done = Rc::<RefCell<Vec<StudentAction>>>::default();
        let act = Rc::clone(&done);
        let act = Box::new(move |action| act.borrow_mut().push(action));
        let monitors = Rc::new(Cell::new(2));
        let placed = Rc::<RefCell<Vec<String>>>::default();
        let screen =
            Box::new(NoScreen { monitors: Rc::clone(&monitors), placed: Rc::clone(&placed) });
        let windows = StudentWindows::new("LAB-07", inbox.clone(), screen, act).unwrap();
        Self { stage, inbox, windows, done, monitors, placed }
    }

    fn sees(&self, change: impl FnOnce(&mut Scene)) {
        let mut scene = Scene::default();
        change(&mut scene);
        self.inbox.put(scene);
        self.windows.update();
        self.stage.wait(Duration::from_millis(50));
    }

    fn click<W: ComponentHandle>(&self, window: &W, name: &str) {
        window.window().take_snapshot().unwrap();
        let found = ElementHandle::find_by_accessible_label(window, name).last();
        let element = found.unwrap_or_else(|| panic!("there is no {name:?}"));
        let (at, size) = (element.absolute_position(), element.size());
        self.stage.on(window).click(at.x + size.width / 2.0, at.y + size.height / 2.0);
    }
}

fn letter(id: u64, kind: LetterKind) -> Received {
    let can_close = !matches!(kind, LetterKind::Message { keep_open: true, .. });
    let letter = Letter { id: MessageId(id), text: "What makes clouds?".into(), kind };
    Received { from: "Ms Okonkwo".into(), letter, can_close }
}

fn question(several: bool, own_words: bool) -> LetterKind {
    let choices = ["Evaporation", "Condensation", "Magic"].map(String::from).to_vec();
    LetterKind::Question { choices, several, own_words }
}

#[test]
fn the_banner_shows_while_someone_looks_closely() {
    let pupil = Pupil::new();
    let banner = pupil.windows.banner();
    assert!(!banner.window().is_visible());
    pupil.sees(|scene| scene.watching.close_up = vec!["Ms Okonkwo".into()]);
    assert!(banner.window().is_visible());
    assert_eq!(banner.get_text(), "Ms Okonkwo is looking at your screen");
    assert_eq!(banner.get_kind(), BannerKind::Looking);

    // Alt+F4 doesn't get rid of it.
    banner.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
    assert!(banner.window().is_visible());
    pupil.sees(|_| ());
    assert!(!banner.window().is_visible());
}

#[test]
fn eyes_up_covers_every_monitor() {
    let pupil = Pupil::new();
    let eyes_up = |text: &str| Some(EyesUp { from: "Ms Okonkwo".into(), text: text.into() });
    pupil.sees(|scene| scene.eyes_up = eyes_up(""));
    let covers = pupil.windows.covers();
    assert_eq!(covers.len(), 2);
    assert!(covers.iter().all(|cover| cover.get_text() == "Eyes up, please"));
    pupil.sees(|scene| scene.eyes_up = eyes_up("Look at the globe"));
    assert!(covers.iter().all(|cover| cover.get_text() == "Look at the globe"));

    // A projector is plugged in, and then two are unplugged.
    pupil.monitors.set(3);
    pupil.windows.keep_in_place();
    let covers = pupil.windows.covers();
    assert_eq!(covers.len(), 3);
    assert!(covers.iter().all(|cover| cover.window().is_visible()));
    assert_eq!(covers[2].get_text(), "Look at the globe");
    pupil.monitors.set(1);
    pupil.windows.keep_in_place();
    assert_eq!(pupil.windows.covers().len(), 1);
    assert!(!covers[2].window().is_visible());

    pupil.sees(|_| ());
    assert!(pupil.windows.covers().is_empty());
}
