//! Uses the student's windows the way a student does, drawn off-screen.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use i_slint_backend_testing::ElementHandle;
use jiff::{SignedDuration, Timestamp};
use roomwright_student::{
    SceneInbox, StudentWindows, Surroundings, View,
    ui::{
        BannerKind, BannerWindow, CallWindow, CameraWindow, EyesUpWindow, LetterWindow,
        MoreTimeWindow, NoteKind, NotesWindow, ShareWindow,
    },
};
use rw_media::Frame;
use rw_proto::{
    Answer, Blocked, InputEvent, Letter, LetterKind, MessageId, PointerButton, PowerAction,
    ScreenState, ShareOptions, StreamId, UsageSettings,
};
use rw_student::{
    CameraHere, CameraStage, Deed, Ending, EyesUp, Leaving, News, NotesShown, Password, Received,
    Refused, RulesShown, Scene, SharedScreen, SoundLimit, StudentAction, TimeLeft, VoiceHere,
    VoiceStage,
};
use rw_ui::offscreen::Stage;
use slint::{ComponentHandle, Model, Rgba8Pixel, SharedPixelBuffer, platform::Key};

/// Monitors that nobody can see, and what was placed on them.
struct NoScreen {
    monitors: Rc<Cell<usize>>,
    placed: Rc<RefCell<Vec<String>>>,
}

impl Surroundings for NoScreen {
    fn monitors(&self) -> usize {
        self.monitors.get()
    }

    fn banner(&self, _window: &BannerWindow) {
        self.placed.borrow_mut().push("banner".into());
    }

    fn call(&self, _window: &CallWindow) {
        self.placed.borrow_mut().push("call".into());
    }

    fn camera(&self, window: &CameraWindow, below: f32) {
        let place = if window.get_on() { "corner" } else { "top" };
        self.placed.borrow_mut().push(format!("camera {place} {below}"));
    }

    fn notes(&self, _window: &NotesWindow) {
        self.placed.borrow_mut().push("notes".into());
    }

    fn cover(&self, _window: &EyesUpWindow, monitor: usize) {
        self.placed.borrow_mut().push(format!("cover {monitor}"));
    }

    fn close_panels(&self) {
        self.placed.borrow_mut().push("no panels".into());
    }

    fn place_shared(&self, window: &ShareWindow) {
        let place = if window.get_covering() { "covers" } else { "beside" };
        self.placed.borrow_mut().push(format!("shared {place}"));
    }

    fn raise_shared(&self, _window: &ShareWindow) -> bool {
        self.placed.borrow_mut().push("shared raised".into());
        true
    }

    fn raise_letter(&self, _window: &LetterWindow) {
        self.placed.borrow_mut().push("letter raised".into());
    }

    fn hand_over(&self, _window: &MoreTimeWindow) -> bool {
        self.placed.borrow_mut().push("keyboard".into());
        true
    }

    fn save_picture(
        &self,
        name: &str,
        picture: &SharedPixelBuffer<Rgba8Pixel>,
    ) -> Result<String, String> {
        self.placed.borrow_mut().push(format!("saved {name} {}", picture.width()));
        Ok("Pictures".into())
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
        let act = Rc::new(move |action| act.borrow_mut().push(action));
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

    /// A picture of a shared screen arrives.
    fn gets(&self, stream: u32, width: u32) {
        let picture = View::Picture(SharedPixelBuffer::new(width, width / 2));
        self.inbox.put_view(StreamId(stream), picture);
        self.windows.update();
    }

    /// What was placed since the last time.
    fn placed(&self) -> Vec<String> {
        self.placed.take()
    }

    fn click<W: ComponentHandle>(&self, window: &W, name: &str) {
        let (x, y) = self.centre(window, name);
        self.stage.on(window).click(x, y);
    }

    fn centre<W: ComponentHandle>(&self, window: &W, name: &str) -> (f32, f32) {
        window.window().take_snapshot().unwrap();
        let found = ElementHandle::find_by_accessible_label(window, name).last();
        let element = found.unwrap_or_else(|| panic!("there is no {name:?}"));
        let (at, size) = (element.absolute_position(), element.size());
        (at.x + size.width / 2.0, at.y + size.height / 2.0)
    }
}

fn letter(id: u64, kind: LetterKind) -> Received {
    let can_close = !matches!(kind, LetterKind::Message { keep_open: true, .. });
    let letter = Letter { id: MessageId(id), text: "What makes clouds?".into(), kind };
    Received { from: "Ms Okonkwo".into(), letter, can_close }
}

/// A teacher's screen in a window that the student can close.
fn shared() -> SharedScreen {
    let options = ShareOptions {
        offer: 1,
        stream: StreamId(1000),
        whose: None,
        full_screen: false,
        can_close: true,
        can_save: true,
        lock_input: false,
        can_control: false,
    };
    SharedScreen { from: "Ms Okonkwo".into(), options }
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

#[test]
fn a_message_is_closed_by_reading_it() {
    let pupil = Pupil::new();
    let window = pupil.windows.letter();
    let message = LetterKind::Message { keep_open: false, lock_input: false };
    pupil.sees(|scene| scene.letters = vec![letter(4, message)]);
    pupil.stage.show(window, 480.0, 260.0, 1.0).unwrap();
    pupil.click(window, "Got it");
    assert_eq!(*pupil.done.borrow(), [StudentAction::Close(MessageId(4))]);
}

#[test]
fn a_message_that_has_to_stay_cannot_be_closed() {
    let pupil = Pupil::new();
    let window = pupil.windows.letter();
    let message = LetterKind::Message { keep_open: true, lock_input: false };
    pupil.sees(|scene| scene.letters = vec![letter(4, message)]);
    pupil.stage.show(window, 480.0, 260.0, 1.0).unwrap();
    assert!(ElementHandle::find_by_accessible_label(window, "Got it").next().is_none());
    window.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
    assert!(pupil.done.borrow().is_empty() && window.window().is_visible());
}

#[test]
fn a_question_is_answered_by_choosing_and_writing() {
    let pupil = Pupil::new();
    let window = pupil.windows.letter();
    pupil.sees(|scene| scene.letters = vec![letter(9, question(false, true))]);
    pupil.stage.show(window, 480.0, 460.0, 1.0).unwrap();
    assert!(!window.get_can_send());
    pupil.click(window, "Magic");
    pupil.click(window, "Condensation");
    let picked: Vec<bool> = window.get_picked().iter().collect();
    assert_eq!(picked, [false, true, false], "one choice replaces the other");
    pupil.click(window, "Your answer");
    pupil.stage.on(window).type_text("and dust");

    // Another message arrives in the middle of it.
    let message = LetterKind::Message { keep_open: false, lock_input: false };
    pupil.sees(|scene| {
        scene.letters = vec![letter(9, question(false, true)), letter(10, message)];
    });
    assert_eq!(window.get_place(), "1 of 2");
    assert_eq!(window.get_answer(), "and dust");
    pupil.click(window, "Send answer");
    let answer = Answer { choices: vec![1], text: "and dust".into() };
    assert_eq!(*pupil.done.borrow(), [StudentAction::Answer { id: MessageId(9), answer }]);
}

#[test]
fn a_half_finished_answer_waits_for_a_message_that_goes_first() {
    let pupil = Pupil::new();
    let window = pupil.windows.letter();
    let asked = letter(9, question(false, true));
    pupil.sees(|scene| scene.letters = vec![asked.clone()]);
    pupil.stage.show(window, 480.0, 460.0, 1.0).unwrap();
    pupil.click(window, "Condensation");
    pupil.click(window, "Your answer");
    pupil.stage.on(window).type_text("and");

    let message = LetterKind::Message { keep_open: true, lock_input: true };
    pupil.sees(|scene| scene.letters = vec![letter(10, message), asked.clone()]);
    assert!(!window.get_question() && window.get_answer().is_empty());
    pupil.sees(|scene| scene.letters = vec![asked.clone()]);
    assert_eq!(window.get_answer(), "and");
    pupil.click(window, "Send answer");
    let answer = Answer { choices: vec![1], text: "and".into() };
    assert_eq!(*pupil.done.borrow(), [StudentAction::Answer { id: MessageId(9), answer }]);

    // Asked again, it is a new question.
    pupil.sees(|_| ());
    pupil.sees(|scene| scene.letters = vec![asked.clone()]);
    assert!(window.get_answer().is_empty() && !window.get_can_send());
}

#[test]
fn several_choices_can_be_ticked_and_unticked() {
    let pupil = Pupil::new();
    let window = pupil.windows.letter();
    pupil.sees(|scene| scene.letters = vec![letter(1, question(true, false))]);
    pupil.stage.show(window, 480.0, 420.0, 1.0).unwrap();
    for name in ["Evaporation", "Magic", "Condensation", "Magic"] {
        pupil.click(window, name);
    }
    pupil.click(window, "Send answer");
    let answer = Answer { choices: vec![0, 1], text: String::new() };
    assert_eq!(*pupil.done.borrow(), [StudentAction::Answer { id: MessageId(1), answer }]);
}

#[test]
fn the_panel_lists_viewers_and_raises_a_hand() {
    let pupil = Pupil::new();
    let panel = pupil.windows.panel();
    pupil.sees(|scene| {
        scene.watching.connected = vec!["Mr Lind".into(), "Ms Okonkwo".into()];
        scene.watching.on_wall = vec!["Ms Okonkwo".into()];
    });
    pupil.stage.show(panel, 400.0, 440.0, 1.0).unwrap();
    assert_eq!(panel.get_viewers().row_count(), 2);
    pupil.click(panel, "Put my hand up");
    pupil.sees(|scene| scene.hand_up = true);
    pupil.click(panel, "Take my hand down");
    let expected = [StudentAction::RaiseHand(true), StudentAction::RaiseHand(false)];
    assert_eq!(*pupil.done.borrow(), expected);
}

fn seconds(seconds: i64) -> SignedDuration {
    SignedDuration::from_secs(seconds)
}

#[test]
fn a_countdown_runs_in_the_corner_until_it_is_called_off() {
    let pupil = Pupil::new();
    let notes = pupil.windows.notes();
    let starts = Timestamp::now();
    let leaving = Leaving {
        from: "Ms Okonkwo".into(),
        action: PowerAction::ShutDown,
        at: starts + seconds(90),
    };
    pupil.sees(|scene| scene.leaving = Some(leaving.clone()));
    assert!(notes.window().is_visible());
    assert_eq!(notes.get_leaving(), "This PC shuts down");
    assert_eq!(notes.get_advice(), "Ms Okonkwo is switching it off. Save your work now.");
    assert_eq!(pupil.placed(), ["notes"]);

    pupil.windows.tick_at(starts + seconds(45));
    assert_eq!((notes.get_remaining().as_str(), notes.get_urgent()), ("0:45", false));
    assert!((notes.get_share() - 0.5).abs() < 0.02, "{}", notes.get_share());
    pupil.windows.tick_at(starts + seconds(80) + SignedDuration::from_millis(1));
    assert_eq!((notes.get_remaining().as_str(), notes.get_urgent()), ("0:10", true));
    assert!(pupil.placed().is_empty(), "it doesn't jump around");

    // Alt+F4 doesn't get rid of it, and it stays while Windows closes programs.
    notes.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
    pupil.windows.tick_at(starts + seconds(95));
    assert!(notes.window().is_visible() && notes.get_remaining().is_empty());
    assert!(notes.get_advice().starts_with("Windows is closing your programs"));
    pupil.sees(|_| ());
    assert!(!notes.window().is_visible());
}

#[test]
fn what_was_done_shows_for_a_moment_and_stays_in_the_panel() {
    let pupil = Pupil::new();
    let notes = pupil.windows.notes();
    let tell = |from: &str, deed| {
        pupil.inbox.tell(News { from: from.into(), deed });
        pupil.windows.update();
    };
    let shown = || notes.get_notes().iter().map(|note| note.text.to_string()).collect::<Vec<_>>();
    tell("Ms Okonkwo", Deed::Opened("https://example.org/".into()));
    assert!(notes.window().is_visible());
    assert_eq!(shown(), ["Ms Okonkwo opened example.org"]);
    assert_eq!(notes.get_notes().row_data(0).unwrap().kind, NoteKind::Opened);
    for name in ["Star Hopper", "Chat", "Music"] {
        tell("Mr Lind", Deed::Closed(name.into()));
    }
    let latest = ["Mr Lind closed Star Hopper", "Mr Lind closed Chat", "Mr Lind closed Music"];
    assert_eq!(shown(), latest, "the oldest makes room");
    assert_eq!(pupil.placed().len(), 4);
    pupil.windows.tick();
    assert!(pupil.placed().is_empty() && notes.window().is_visible());

    pupil.windows.tick_at(Timestamp::now() + seconds(9));
    assert!(!notes.window().is_visible());
    let panel = pupil.windows.panel();
    let lately: Vec<_> = panel.get_lately().iter().map(|row| row.text.to_string()).collect();
    assert_eq!((lately.len(), lately[0].as_str()), (4, "Mr Lind closed Music"));
    for number in 0..20 {
        tell("Mr Lind", Deed::SetVolume(number));
    }
    assert_eq!(panel.get_lately().row_count(), 12);
}

#[test]
fn the_panel_says_how_loud_it_may_be() {
    let pupil = Pupil::new();
    let panel = pupil.windows.panel();
    pupil.sees(|scene| {
        scene.sound = Some(SoundLimit { from: "Ms Okonkwo".into(), loudest: 30 });
    });
    let limits: Vec<_> = panel.get_limits().iter().collect();
    assert_eq!(limits, ["Ms Okonkwo keeps the sound at 30% or lower for now"]);
    pupil.sees(|_| ());
    assert_eq!(panel.get_limits().row_count(), 0);
}

fn exam() -> RulesShown {
    RulesShown {
        from: "Ms Okonkwo".into(),
        name: "Exam".into(),
        lines: vec!["Only 3 websites are available".into(), "Printing is turned off".into()],
        until: None,
    }
}

/// So much is left, and a teacher can give more.
fn left(minutes: u32) -> TimeLeft {
    TimeLeft { minutes, can_extend: true, ..TimeLeft::default() }
}

#[test]
fn the_panel_tells_which_rules_apply() {
    let pupil = Pupil::new();
    let panel = pupil.windows.panel();
    pupil.sees(|scene| {
        scene.rules = Some(exam());
        scene.time = Some(TimeLeft { can_extend: false, ..left(80) });
    });
    pupil.stage.show(panel, 400.0, 560.0, 1.0).unwrap();
    assert_eq!(
        (panel.get_rules(), panel.get_rules_note()),
        ("Exam".into(), "Ms Okonkwo set these rules.".into())
    );
    assert_eq!(panel.get_rule_lines().iter().collect::<Vec<_>>(), exam().lines);
    assert_eq!(panel.get_time_left(), "1 hour 20 minutes left today");
    let button = || ElementHandle::find_by_accessible_label(panel, "More time…").next();
    assert!(button().is_none(), "nobody has set a password for that");
    assert!(pupil.windows.summary().ends_with("1 hour 20 minutes left today"));

    pupil.sees(|scene| scene.time = Some(left(80)));
    panel.window().take_snapshot().unwrap();
    assert!(button().is_some() && panel.get_rules().is_empty());
    pupil.sees(|_| ());
    assert!(panel.get_time_left().is_empty() && panel.get_rule_lines().row_count() == 0);
}

#[test]
fn the_panel_tells_what_is_noted() {
    let pupil = Pupil::new();
    let panel = pupil.windows.panel();
    let notes = NotesShown {
        from: "Ms Okonkwo".into(),
        settings: UsageSettings { programs: true, ..UsageSettings::default() },
        readers: vec!["Room 12".into()],
    };
    pupil.sees(|scene| scene.notes = Some(notes.clone()));
    pupil.stage.show(panel, 400.0, 560.0, 1.0).unwrap();
    let card = || {
        let label = "This PC keeps notes about how it is used";
        ElementHandle::find_by_accessible_label(panel, label).next()
    };
    let about = card().unwrap().accessible_description().unwrap();
    assert!(about.contains("Room 12 can read them") && about.contains("30 days"), "{about}");
    assert_eq!(panel.get_note_lines().row_count(), 2);
    pupil.sees(|_| ());
    panel.window().take_snapshot().unwrap();
    assert!(card().is_none());
}

#[test]
fn the_last_minutes_stand_in_the_corner_unless_they_are_in_the_way() {
    let pupil = Pupil::new();
    let notes = pupil.windows.notes();
    let has = |minutes| pupil.sees(|scene| scene.time = Some(left(minutes)));
    has(6);
    assert!(!notes.window().is_visible());
    has(5);
    assert!(notes.window().is_visible());
    assert_eq!((notes.get_time_left().as_str(), pupil.placed().len()), ("5 minutes left today", 1));
    has(4);
    assert_eq!(notes.get_time_left(), "4 minutes left today");
    assert!(pupil.placed().is_empty(), "it doesn't jump around");

    pupil.stage.show(notes, 380.0, notes.get_wanted_height(), 1.0).unwrap();
    pupil.click(notes, "Hide the time");
    assert!(!notes.window().is_visible());
    has(3);
    assert!(!notes.window().is_visible());
    // The next time it is short again, that is news.
    has(20);
    has(5);
    assert!(notes.window().is_visible());
}

#[test]
fn the_time_for_today_ends_with_a_countdown() {
    let pupil = Pupil::new();
    let notes = pupil.windows.notes();
    let starts = Timestamp::now();
    let ends = |time: &mut TimeLeft| {
        time.ending = Some(Ending { action: PowerAction::SignOut, at: starts + seconds(60) });
    };
    pupil.sees(|scene| ends(scene.time.insert(left(0))));
    assert_eq!(notes.get_leaving(), "You will be signed out");
    assert_eq!(notes.get_advice(), "Your time for today is up. Save your work now.");
    assert!(notes.get_can_extend() && notes.get_time_left().is_empty());
    pupil.windows.tick_at(starts + seconds(15));
    assert_eq!(notes.get_remaining(), "0:45");

    // A teacher switches the PC off before that, and their countdown can't be extended.
    let action = PowerAction::ShutDown;
    pupil.sees(|scene| {
        ends(scene.time.insert(left(0)));
        let at = starts + seconds(30);
        scene.leaving = Some(Leaving { from: "Ms Okonkwo".into(), action, at });
    });
    assert_eq!(notes.get_leaving(), "This PC shuts down");
    assert!(!notes.get_can_extend());
    pupil.sees(|scene| scene.time = Some(left(15)));
    assert!(!notes.window().is_visible());
}

#[test]
fn a_teacher_gives_more_time_with_their_password() {
    let pupil = Pupil::new();
    let (panel, window) = (pupil.windows.panel(), pupil.windows.more_time());
    pupil.sees(|scene| scene.time = Some(left(12)));
    pupil.stage.show(panel, 400.0, 440.0, 1.0).unwrap();
    pupil.click(panel, "More time…");
    assert!(window.window().is_visible());
    pupil.placed();
    pupil.windows.keep_in_place();
    pupil.windows.keep_in_place();
    assert_eq!(pupil.placed(), ["keyboard"], "only once, or nobody could do anything else");

    pupil.stage.show(window, 420.0, 330.0, 1.0).unwrap();
    pupil.stage.on(window).type_text("wrong");
    let field = ElementHandle::find_by_accessible_label(window, "The teacher's password").last();
    assert_eq!(field.unwrap().accessible_value().unwrap(), "", "nobody else can read it");
    pupil.stage.on(window).key(Key::Return);
    let asks = |password: &str, minutes| {
        [StudentAction::MoreTime { password: Password(password.into()), minutes }]
    };
    assert_eq!(pupil.done.take(), asks("wrong", 15));
    assert!(window.get_password().is_empty() && window.get_busy());
    // Pressed twice, it still counts as one try.
    pupil.stage.on(window).key(Key::Return);
    assert!(pupil.done.borrow().is_empty());

    let refuse = |number| {
        let reason = "That isn't the password".into();
        let refused = Some(Refused { number, reason });
        pupil.sees(|scene| scene.time = Some(TimeLeft { refused, ..left(12) }));
    };
    refuse(1);
    assert_eq!(
        (window.get_problem().as_str(), window.get_busy()),
        ("That isn't the password", false)
    );
    window.window().take_snapshot().unwrap();
    pupil.stage.on(window).type_text("also wrong");
    pupil.stage.on(window).key(Key::Return);
    assert!(window.get_problem().is_empty());
    // The time goes on, and the old answer doesn't count for the new try.
    pupil.sees(|scene| {
        let refused = Some(Refused { number: 1, reason: "That isn't the password".into() });
        scene.time = Some(TimeLeft { refused, ..left(11) });
    });
    assert!(window.get_busy() && window.get_problem().is_empty());
    refuse(2);
    assert!(!window.get_busy() && !window.get_problem().is_empty());
    pupil.done.take();

    window.window().take_snapshot().unwrap();
    pupil.click(window, "30 min");
    pupil.click(window, "The teacher's password");
    pupil.stage.on(window).type_text("chalk dust");
    pupil.click(window, "Give more time");
    assert_eq!(pupil.done.take(), asks("chalk dust", 30));
    let from = "A teacher at this PC".into();
    pupil.inbox.tell(News { from, deed: Deed::GaveTime(30) });
    pupil.sees(|scene| scene.time = Some(left(41)));
    assert!(!window.window().is_visible());
    let told = pupil.windows.notes().get_notes().row_data(0).unwrap();
    assert_eq!(told.text, "A teacher at this PC gave you 30 minutes more");
    assert_eq!(told.kind, NoteKind::Time);
}

#[test]
fn nothing_is_left_of_a_password_that_nobody_used() {
    let pupil = Pupil::new();
    let (panel, window) = (pupil.windows.panel(), pupil.windows.more_time());
    pupil.sees(|scene| scene.time = Some(left(12)));
    pupil.stage.show(panel, 400.0, 440.0, 1.0).unwrap();
    for close in [0, 1, 2] {
        pupil.click(panel, "More time…");
        pupil.stage.show(window, 420.0, 330.0, 1.0).unwrap();
        pupil.stage.on(window).type_text("chalk");
        assert_eq!(window.get_password(), "chalk");
        match close {
            0 => pupil.stage.on(window).key(Key::Escape),
            1 => window.window().dispatch_event(slint::platform::WindowEvent::CloseRequested),
            // The limit has gone while the teacher was typing.
            _ => pupil.sees(|_| ()),
        }
        assert!(!window.window().is_visible() && window.get_password().is_empty(), "{close}");
    }
    assert!(pupil.done.borrow().is_empty());
}

#[test]
fn what_the_rules_do_can_be_read_a_little_longer() {
    let pupil = Pupil::new();
    let notes = pupil.windows.notes();
    let tell = |deed| {
        pupil.inbox.tell(News { from: "Ms Okonkwo".into(), deed });
        pupil.windows.update();
    };
    let page = || Deed::LeftPage {
        what: Blocked::Site("starhopper.example".into()),
        text: Some("Not in class, please.".into()),
    };
    tell(page());
    tell(Deed::StoppedProgram("Star Hopper".into()));
    assert_eq!(notes.get_notes().row_count(), 2);
    assert_eq!(notes.get_notes().row_data(0).unwrap().kind, NoteKind::Blocked);
    let now = Timestamp::now();
    pupil.windows.tick_at(now + seconds(9));
    let left: Vec<_> = notes.get_notes().iter().map(|note| note.text).collect();
    assert_eq!(left, ["starhopper.example was closed. Not in class, please."]);
    pupil.windows.tick_at(now + seconds(21));
    assert!(!notes.window().is_visible());

    // Trying the same again and again doesn't push everything else out of the list.
    for _ in 0..5 {
        tell(page());
    }
    assert_eq!(pupil.windows.panel().get_lately().row_count(), 3);
}

#[test]
fn the_banner_stays_above_the_covers() {
    let pupil = Pupil::new();
    pupil.sees(|scene| {
        scene.eyes_up = Some(EyesUp { from: "Ms Okonkwo".into(), text: String::new() });
        scene.watching.control = Some("Ms Okonkwo".into());
    });
    assert_eq!(pupil.placed(), ["cover 0", "cover 1", "banner"]);
    pupil.windows.keep_in_place();
    assert_eq!(pupil.placed(), ["no panels", "cover 0", "cover 1", "banner"]);
    pupil.sees(|_| ());
    pupil.placed();
    pupil.windows.keep_in_place();
    assert!(pupil.placed().is_empty());
}

#[test]
fn a_call_is_up_to_the_student() {
    let pupil = Pupil::new();
    let (call, banner) = (pupil.windows.call(), pupil.windows.banner());
    let sees = |stage, is_recorded| {
        pupil.sees(|scene| {
            scene.watching.connected = vec!["Ms Okonkwo".into()];
            scene.voice = Some(VoiceHere { from: "Ms Okonkwo".into(), stage, is_recorded });
        });
    };
    let note = || pupil.windows.panel().get_viewers().row_data(0).unwrap().note;
    let lay_out = || {
        pupil.stage.show(call, 400.0, call.get_wanted_height(), 1.0).unwrap();
    };
    // Speaking to the class is no question.
    sees(VoiceStage::Speech, false);
    assert!(!call.window().is_visible());
    assert_eq!(banner.get_text(), "Ms Okonkwo is speaking to you");
    assert!(note().ends_with("Is speaking to you."), "{}", note());

    pupil.placed();
    sees(VoiceStage::Ringing, false);
    assert!(call.window().is_visible() && !call.get_talking() && !banner.window().is_visible());
    assert_eq!(pupil.placed(), ["call"]);
    lay_out();
    pupil.click(call, "Not now");
    let (x, y) = pupil.centre(call, "Accept");
    pupil.stage.on(call).click(x, y);
    assert_eq!(pupil.done.take(), [StudentAction::EndCall, StudentAction::TakeCall]);
    call.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
    assert!(call.window().is_visible());

    sees(VoiceStage::Talking, false);
    assert_eq!(banner.get_kind(), BannerKind::Talking);
    assert!(banner.get_text().ends_with("your microphone is on"));
    assert!(ElementHandle::find_by_accessible_label(call, "Accept").next().is_none());
    lay_out();
    pupil.stage.on(call).click(x, y);
    assert_eq!(pupil.done.take(), [], "a double click doesn't hang up");
    pupil.windows.keep_in_place();
    assert_eq!(pupil.placed(), ["banner", "call", "banner", "call"]);
    sees(VoiceStage::Talking, true);
    assert_eq!(banner.get_text(), "You are talking with Ms Okonkwo, who is recording it");
    assert!(call.get_recorded());
    lay_out();
    pupil.click(call, "Hang up");
    assert_eq!(pupil.done.take(), [StudentAction::EndCall]);
    pupil.sees(|_| ());
    assert!(!call.window().is_visible() && !banner.window().is_visible());
}

#[test]
fn a_camera_goes_on_and_off_with_the_student() {
    let pupil = Pupil::new();
    let (camera, banner) = (pupil.windows.camera(), pupil.windows.banner());
    let sees = |stage, trouble: Option<&str>, is_called: bool| {
        pupil.sees(|scene| {
            let from = || "Ms Okonkwo".to_owned();
            scene.watching.connected = vec![from()];
            scene.camera =
                Some(CameraHere { from: from(), stage, trouble: trouble.map(Into::into) });
            let (stage, is_recorded) = (VoiceStage::Ringing, false);
            scene.voice = is_called.then(|| VoiceHere { from: from(), stage, is_recorded });
        });
    };
    let lay_out = |width| {
        pupil.stage.show(camera, width, camera.get_wanted_height(), 1.0).unwrap();
    };
    let seen = Frame::filled(64, 48, [90, 120, 150, 255]).unwrap();
    let width_seen = || {
        pupil.windows.update();
        camera.get_picture().size().width
    };
    pupil.placed();
    sees(CameraStage::Asked, None, false);
    assert!(camera.window().is_visible() && !camera.get_on() && !banner.window().is_visible());
    assert_eq!(pupil.placed(), ["camera top 0"]);
    lay_out(400.0);
    pupil.click(camera, "Not now");
    pupil.click(camera, "Switch my camera on");
    assert_eq!(pupil.done.take(), [StudentAction::CameraOff, StudentAction::CameraOn]);
    camera.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
    assert!(camera.window().is_visible());
    pupil.inbox.put_own(&seen);
    assert_eq!(width_seen(), 0, "it isn't on yet");

    // A call and the question don't cover each other.
    sees(CameraStage::Asked, None, true);
    let call = pupil.windows.call();
    let below = call.get_wanted_height() + 8.0;
    assert_eq!(pupil.placed(), ["call".to_owned(), format!("camera top {below}")]);

    sees(CameraStage::On, None, false);
    assert_eq!(pupil.placed(), ["banner", "camera corner 0"]);
    assert_eq!(banner.get_kind(), BannerKind::Camera);
    assert_eq!(banner.get_text(), "Ms Okonkwo sees you through your camera");
    pupil.inbox.put_own(&seen);
    assert_eq!(width_seen(), 64);
    lay_out(272.0);
    let says = |text: &str| ElementHandle::find_by_accessible_label(camera, text).next().is_some();
    assert!(says("What Ms Okonkwo sees") && says("Ms Okonkwo sees you"));
    let trouble = "another program is using the camera.";
    sees(CameraStage::On, Some(trouble), false);
    lay_out(272.0);
    assert!(says(&format!("Nothing can be seen: {trouble}")) && !says("What Ms Okonkwo sees"));
    pupil.windows.keep_in_place();
    pupil.click(camera, "Switch my camera off");
    assert_eq!(pupil.done.take(), [StudentAction::CameraOff]);

    pupil.sees(|_| ());
    assert!(!camera.window().is_visible() && !banner.window().is_visible());
    assert_eq!(width_seen(), 0, "the last picture doesn't stay");
}

#[test]
fn a_shared_screen_shows_whose_it_is_and_the_newest_picture() {
    let pupil = Pupil::new();
    let window = pupil.windows.shared();
    let width = || window.get_picture().size().width;
    pupil.sees(|scene| scene.shared = Some(shared()));
    assert!(window.window().is_visible());
    assert_eq!(window.get_caption(), "Ms Okonkwo is showing their screen");
    pupil.gets(1000, 640);
    assert_eq!(width(), 640);
    pupil.gets(999, 320);
    assert_eq!(width(), 640, "this one belongs to a share that is over");

    pupil.inbox.put_view(StreamId(1000), View::Paused(ScreenState::NoUser));
    pupil.windows.update();
    assert_eq!(window.get_pause(), "Nobody is signed in on that PC right now.");
    pupil.gets(1000, 800);
    assert!(window.get_pause().is_empty());

    // Another screen doesn't begin with the last one's picture.
    pupil.sees(|scene| {
        let mut other = shared();
        other.options.stream = StreamId(1001);
        other.options.whose = Some("Amira Khan".into());
        scene.shared = Some(other);
    });
    assert_eq!(window.get_caption(), "Ms Okonkwo is showing Amira Khan's screen");
    assert_eq!(width(), 0);
    pupil.sees(|_| ());
    assert!(!window.window().is_visible());
}

#[test]
fn a_shared_screen_is_closed_only_with_permission() {
    let pupil = Pupil::new();
    let window = pupil.windows.shared();
    let close = || window.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
    pupil.sees(|scene| scene.shared = Some(shared()));
    pupil.stage.show(window, 960.0, 640.0, 1.0).unwrap();
    pupil.gets(1000, 640);
    // The button, the one in the title bar and the Escape key.
    pupil.click(window, "Close");
    close();
    pupil.click(window, "Actual size");
    pupil.stage.on(window).key(Key::Escape);
    assert_eq!(pupil.done.take(), [const { StudentAction::CloseShared }; 3]);

    pupil.sees(|scene| {
        let mut stays = shared();
        stays.options.can_close = false;
        scene.shared = Some(stays);
    });
    window.window().take_snapshot().unwrap();
    assert!(ElementHandle::find_by_accessible_label(window, "Close").next().is_none());
    close();
    pupil.stage.on(window).key(Key::Escape);
    assert!(pupil.done.borrow().is_empty() && window.window().is_visible());
}

#[test]
fn whoever_has_the_turn_works_on_the_shared_screen() {
    let pupil = Pupil::new();
    let window = pupil.windows.shared();
    let turn = |can_control| {
        pupil.sees(|scene| {
            let mut screen = shared();
            screen.options.can_control = can_control;
            scene.shared = Some(screen);
        });
    };
    turn(false);
    pupil.stage.show(window, 960.0, 640.0, 1.0).unwrap();
    pupil.gets(1000, 640);
    pupil.click(window, "The shared screen");
    pupil.stage.on(window).type_text("no");
    assert!(pupil.done.borrow().is_empty());

    turn(true);
    pupil.click(window, "The shared screen");
    pupil.stage.on(window).type_text("y");
    pupil.stage.on(window).key(Key::Escape);
    let done = pupil.done.take();
    let used: Vec<&InputEvent> = done
        .iter()
        .map(|action| match action {
            StudentAction::UseShared(event) => event,
            other => panic!("{other:?}"),
        })
        .collect();
    let middle = |place: u16| (32_000..33_600).contains(&place);
    assert!(
        matches!(
            used[..],
            [
                InputEvent::Move { .. },
                InputEvent::Button { button: PointerButton::Left, down: true, x, y },
                InputEvent::Button { button: PointerButton::Left, down: false, .. },
                InputEvent::Text('y'),
                InputEvent::Key { key: 0x1B, down: true },
                InputEvent::Key { key: 0x1B, down: false },
            ] if middle(*x) && middle(*y)
        ),
        "{used:?}"
    );
}

#[test]
fn a_picture_of_the_shared_screen_can_be_kept() {
    let pupil = Pupil::new();
    let window = pupil.windows.shared();
    pupil.sees(|scene| scene.shared = Some(shared()));
    pupil.stage.show(window, 960.0, 640.0, 1.0).unwrap();
    pupil.click(window, "Save a picture");
    pupil.placed();
    pupil.gets(1000, 640);
    pupil.click(window, "Save a picture");
    assert_eq!(pupil.placed(), ["saved Ms Okonkwo's screen 640"]);
    assert_eq!(window.get_toast(), "Saved in Pictures");
    pupil.stage.wait(Duration::from_secs(6));
    assert!(window.get_toast().is_empty());

    pupil.sees(|scene| {
        let mut private = shared();
        private.options.can_save = false;
        scene.shared = Some(private);
    });
    window.window().take_snapshot().unwrap();
    assert!(ElementHandle::find_by_accessible_label(window, "Save a picture").next().is_none());
}

#[test]
fn a_shared_screen_stays_behind_messages_and_covers() {
    let pupil = Pupil::new();
    let whole = |can_close| {
        let mut screen = shared();
        screen.options.full_screen = true;
        screen.options.can_close = can_close;
        Some(screen)
    };
    let message = LetterKind::Message { keep_open: false, lock_input: false };
    let interrupted = |scene: &mut Scene, can_close| {
        scene.shared = whole(can_close);
        scene.letters = vec![letter(4, message.clone())];
        scene.eyes_up = Some(EyesUp { from: "Ms Okonkwo".into(), text: String::new() });
        scene.watching.close_up = vec!["Ms Okonkwo".into()];
    };
    pupil.monitors.set(1);
    pupil.sees(|scene| interrupted(scene, false));
    let order = ["shared covers", "shared raised", "letter raised", "cover 0", "banner"];
    // Once before it opens, so that it does so in the right place.
    assert_eq!(pupil.placed(), [&["shared covers"], &order[..]].concat());
    pupil.windows.keep_in_place();
    assert_eq!(pupil.placed(), [&["no panels"], &order[..]].concat());

    // One that can be closed may be covered by whatever the student clicks on.
    pupil.sees(|scene| interrupted(scene, true));
    pupil.placed();
    pupil.windows.keep_in_place();
    assert_eq!(pupil.placed(), ["no panels", "cover 0", "banner"]);
    pupil.sees(|scene| scene.shared = Some(shared()));
    assert_eq!(pupil.placed(), ["shared beside", "shared raised"]);
    pupil.windows.keep_in_place();
    assert!(pupil.placed().is_empty(), "the Start menu is the student's");
}
