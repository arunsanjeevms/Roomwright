//! Recording screens, watching and keeping recordings, and how they are made.

use std::{fs, path::PathBuf, sync::atomic::Ordering, time::Duration};

use roomwright_console::{
    files::Wanted,
    ui::{DeskState, PlayerState, PlayerWindow, SheetKind, TapeState},
};
use rw_console::{RecordWhen, RecordedAs, RecordingFormat, RecordingSettings};
use rw_media::h264::probe;
use rw_record::Film;
use slint::{ComponentHandle, Model, platform::Key};

use crate::teacher::{Student, Teacher, centre};

const EVERYONE: &str = "Record";
const STOP: &str = "Stop recording";
const PASSWORD: &str = "Password for recordings";
const AGAIN: &str = "The same password again";

impl Student {
    fn is_recorded(&self) -> bool {
        !self.watching().recording.is_empty()
    }
}

impl Teacher {
    /// A class whose recordings get a new picture ten times a second. There is none if
    /// this PC can't do video.
    fn with_recorder(size: u32) -> Option<(Self, Vec<Student>)> {
        if !probe().encode || !probe().decode {
            return None;
        }
        let (teacher, students) = Self::with_class(size);
        let settings = RecordingSettings { interval_ms: 100, ..RecordingSettings::default() };
        teacher.handle().set_recording(settings).unwrap();
        Some((teacher, students))
    }

    fn tapes(&self) -> Vec<TapeState> {
        self.desks().iter().map(|desk| desk.tape).collect()
    }

    fn record_chip(&self) -> String {
        self.app.window().get_record_chip().into()
    }

    fn record_note(&self) -> String {
        self.app.window().get_recordings_note().into()
    }

    /// The recordings in the open dialog, by name.
    pub fn listed(&self) -> Vec<String> {
        self.app.window().get_recordings().iter().map(|row| row.name.into()).collect()
    }

    /// Records whoever is chosen, or everyone, for a few pictures.
    fn make_recordings(&self, count: usize) {
        self.click("Record");
        self.until("there is something in each", || {
            let now = self.handle().recording_now();
            now.len() == count && now.values().all(|now| now.since.is_some() && now.bytes > 0)
        });
        std::thread::sleep(Duration::from_millis(600));
        self.click(STOP);
        self.until("they are finished", || {
            let all = self.handle().recordings().unwrap();
            all.iter().all(|it| !it.is_running && it.entry.length.is_some())
        });
    }

    /// Where a recording is, counted from the top of the list.
    fn path_of(&self, index: usize) -> PathBuf {
        self.handle().recordings().unwrap()[index].entry.path.clone()
    }

    /// The label of a button that is about a recording in the open dialog.
    fn about(&self, what: &str, row: usize) -> String {
        let row = self.app.window().get_recordings().row_data(row).unwrap();
        format!("{what} {}, {}", row.name, row.note)
    }

    pub fn watch(&self, row: usize) -> PlayerWindow {
        self.click(&self.about("Watch", row));
        self.player()
    }

    fn player(&self) -> PlayerWindow {
        self.until("the player is there", || self.app.player_window().is_some());
        let player = self.app.player_window().unwrap();
        self.stage.show(&player, 1040.0, 760.0, 1.0).unwrap();
        self.until("it has looked at the recording", || player.get_state() != PlayerState::Opening);
        player
    }

    pub fn press_in(&self, player: &PlayerWindow, label: &str) {
        let (x, y) = centre(player, label);
        self.stage.on(player).click(x, y);
        self.breathe();
    }

    pub fn key_in(&self, player: &PlayerWindow, key: impl Into<slint::SharedString>) {
        let key: slint::SharedString = key.into();
        self.stage.on(player).key(key.as_str());
        self.breathe();
    }

    pub fn shows_recordings(&self) {
        self.app.window().invoke_open(SheetKind::Recordings);
        assert_eq!(self.sheet(), SheetKind::Recordings);
    }
}

#[test]
fn screens_are_recorded_until_the_teacher_stops() {
    let Some((teacher, students)) = Teacher::with_recorder(2) else { return };
    let window = teacher.app.window();
    assert_eq!((teacher.tapes(), teacher.record_chip()), (vec![TapeState::None; 2], "".into()));

    // One of them,
    teacher.click("LAB-01");
    assert!(!window.get_audience().recorded);
    teacher.click(EVERYONE);
    assert_eq!(teacher.toast(), "Recording LAB-01. A banner on the screen says so");
    assert!(window.get_audience().recorded);
    teacher.until("the student is told", || students[0].is_recorded());
    teacher
        .until("it is on the board", || teacher.tapes() == [TapeState::Running, TapeState::None]);
    assert_eq!(teacher.record_chip(), "Recording LAB-01");
    assert!(!students[1].is_recorded());

    // then everyone, for which only the other one is news,
    teacher.main().key(Key::Escape);
    assert!(!window.get_audience().recorded, "there is one more to record");
    teacher.main().holding(Key::Control, |_| {
        teacher.main().holding(Key::Shift, |actor| actor.key("r"));
    });
    teacher.breathe();
    assert_eq!(teacher.toast(), "Recording LAB-02. A banner on the screen says so");
    teacher.until("both are recorded", || teacher.tapes() == [TapeState::Running; 2]);
    assert_eq!(teacher.record_chip(), "Recording 2 screens");

    // and nobody.
    teacher.with_control_and_shift("r");
    assert_eq!(teacher.toast(), "Stopped recording 2 students");
    assert_eq!((teacher.tapes(), teacher.record_chip()), (vec![TapeState::None; 2], "".into()));
    teacher.until("the students are told", || !students.iter().any(Student::is_recorded));
    teacher.shows_recordings();
    teacher.until("both are in the list", || {
        let mut listed = teacher.listed();
        listed.sort();
        listed == ["LAB-01", "LAB-02"]
    });
    teacher.until("the log says so", || {
        let logged = teacher.logged();
        let count = |action: &str| logged.iter().filter(|it| *it == action).count();
        (count("Recorded the screen"), count("Stopped recording the screen")) == (2, 2)
    });
}

#[test]
fn the_dialog_says_what_is_recorded_and_stops_it() {
    let Some((teacher, students)) = Teacher::with_recorder(2) else { return };
    let window = teacher.app.window();
    teacher.click(EVERYONE);
    teacher.until("both are recorded", || teacher.tapes() == [TapeState::Running; 2]);
    // The mark at the edge of the window leads to the list.
    teacher.click("Recording 2 screens");
    assert_eq!(teacher.sheet(), SheetKind::Recordings);
    let now: String = window.get_recording_now().into();
    assert!(now.starts_with("LAB-01 and LAB-02 are being recorded since "), "{now}");
    let grows = || window.get_recordings().iter().all(|row| row.running && !row.size.is_empty());
    teacher.until("they grow in the list", grows);
    // Those under way can be watched, but not deleted.
    teacher.click(&teacher.about("Choose", 0));
    assert!(window.get_recordings_running());
    teacher.click(STOP);
    teacher.until("the students are told", || !students.iter().any(Student::is_recorded));
    assert_eq!(window.get_recording_now(), "");
    teacher.until("they are finished", || {
        window.get_recordings().iter().all(|row| !row.running && !row.note.contains("so far"))
    });
}

#[test]
fn a_recording_is_watched_with_mouse_and_keyboard() {
    let Some((teacher, _students)) = Teacher::with_recorder(1) else { return };
    teacher.make_recordings(1);
    teacher.shows_recordings();
    let player = teacher.watch(0);
    assert_eq!((player.get_state(), player.get_heading()), (PlayerState::Ready, "LAB-01".into()));
    teacher.until("there is a picture", || player.get_picture().size().width > 0);
    let length = player.get_length();
    assert!(length > 0.4, "{length}");
    assert!(player.get_passed().contains(" of "), "{}", player.get_passed());
    assert!(player.get_activity().iter().any(|mark| mark > 0.0));
    // It plays by itself and stops at the end.
    teacher.until("it is over", || !player.get_playing());
    assert!((player.get_position() - length).abs() < 0.01);

    teacher.key_in(&player, Key::Home);
    assert_eq!((player.get_position(), player.get_playing()), (0.0, false));
    teacher.key_in(&player, '.');
    let second = player.get_position();
    assert!(second > 0.0 && second < length, "{second}");
    teacher.key_in(&player, ',');
    assert_eq!(player.get_position(), 0.0);
    teacher.press_in(&player, "Next picture (.)");
    assert_eq!(player.get_position(), second);
    teacher.key_in(&player, Key::RightArrow);
    assert_eq!(player.get_position(), length, "ten seconds are more than there are");
    teacher.key_in(&player, Key::LeftArrow);
    assert_eq!(player.get_position(), 0.0);
    teacher.key_in(&player, ' ');
    assert!(player.get_playing());
    teacher.press_in(&player, "Pause");
    assert!(!player.get_playing());

    // A picture out of it is an ordinary file.
    teacher.press_in(&player, "Save this picture");
    teacher.until("it is saved", || player.get_toast().starts_with("Saved "));
    let saved = fs::read_dir(teacher.folder.path().join("Pictures")).unwrap();
    let saved: Vec<String> =
        saved.map(|file| file.unwrap().file_name().into_string().unwrap()).collect();
    assert!(matches!(saved.as_slice(), [only] if only.starts_with("LAB-01 20")), "{saved:?}");

    // So is a copy of all of it.
    let copy = teacher.folder.path().join("Copy.mp4");
    teacher.save_as.replace(Some(copy.clone()));
    teacher.press_in(&player, "Save as MP4…");
    let text = format!("Saved {}", copy.display());
    teacher.until("the copy is saved", || player.get_toast() == text.as_str());
    assert!(Film::open_path(&copy, &[]).unwrap().is_finished());

    // Closed, it lets go of the file, and it can be opened again.
    player.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
    teacher.breathe();
    assert!(teacher.app.player_window().is_none());
    assert_eq!(teacher.watch(0).get_state(), PlayerState::Ready);
}

#[test]
fn recordings_are_found_copied_and_deleted() {
    let Some((teacher, _students)) = Teacher::with_recorder(2) else { return };
    let window = teacher.app.window();
    teacher.shows_recordings();
    assert!(teacher.sees("Find a recording") && window.get_recordings_count() == 0);
    teacher.main().key(Key::Escape);
    teacher.make_recordings(2);
    teacher.shows_recordings();
    assert_eq!(window.get_recordings_count(), 2);

    // One that isn't in the list any more can't be deleted by mistake.
    let is_first = teacher.listed()[0] == "LAB-01";
    teacher.click(&teacher.about("Choose", usize::from(!is_first)));
    assert_eq!(window.get_recordings_chosen(), 1);
    teacher.fill("Find a recording", "lab-02");
    assert_eq!((teacher.listed(), window.get_recordings_chosen()), (vec!["LAB-02".into()], 0));
    teacher.fill("Find a recording", "student1 lab");
    assert_eq!(teacher.listed(), ["LAB-01"]);
    teacher.fill("Find a recording", "1999");
    assert!(teacher.listed().is_empty());
    teacher.fill("Find a recording", " ");
    assert_eq!(teacher.listed().len(), 2);

    // Both at once go into a folder.
    [0, 1].into_iter().for_each(|row| teacher.click(&teacher.about("Choose", row)));
    let folder = teacher.folder.path().join("For the parents' evening");
    fs::create_dir(&folder).unwrap();
    teacher.picks.replace(vec![folder.clone()]);
    teacher.click("Save copies…");
    let text = format!("Saved 2 recordings in {}", folder.display());
    teacher.until("both are saved", || teacher.toast() == text);
    assert_eq!(teacher.asked_for.borrow().as_slice(), [Wanted::Copies]);
    assert_eq!((teacher.record_note(), teacher.problem()), (String::new(), String::new()));
    let copies: Vec<PathBuf> =
        fs::read_dir(&folder).unwrap().map(|file| file.unwrap().path()).collect();
    assert_eq!(copies.len(), 2, "{copies:?}");
    assert!(copies.iter().all(|copy| Film::open_path(copy, &[]).unwrap().is_finished()));

    // The folder that is shown is the one with the recording in it.
    teacher.click(&teacher.about("Choose", 1));
    let first = teacher.path_of(0);
    teacher.click("Show in folder");
    assert_eq!(teacher.shown_folders.borrow().as_slice(), [first.parent().unwrap()]);

    // Deleting asks first, and closes the window that shows it.
    let player = teacher.watch(0);
    teacher.click("Delete…");
    teacher.click("Keep");
    assert!(!teacher.sees("Keep") && first.exists());
    teacher.click("Delete…");
    teacher.click("Delete");
    teacher.until("it is gone", || teacher.listed().len() == 1);
    assert_eq!(teacher.record_note(), "Deleted 1 recording.");
    assert!(!first.exists() && !player.window().is_visible());
    assert!(teacher.app.player_window().is_none());
    let logged = teacher.logged();
    // With the time at which it was made.
    let count = |action: &str| logged.iter().filter(|it| it.starts_with(action)).count();
    assert_eq!(
        (count("Deleted a recording: 20"), count("Saved a copy of a recording: 20")),
        (1, 2)
    );
}

#[test]
fn an_encrypted_recording_asks_for_its_password_only_elsewhere() {
    let Some((teacher, _students)) = Teacher::with_recorder(1) else { return };
    let window = teacher.app.window();
    let handle = teacher.handle();
    window.invoke_open(SheetKind::RecordSettings);
    teacher.click("Files");
    teacher.click("Encrypt recordings");
    let save = |password: &str, again: &str| {
        teacher.fill(PASSWORD, password);
        if teacher.sees(AGAIN) {
            teacher.fill(AGAIN, again);
        }
        teacher.click("Save");
    };
    teacher.click("Save");
    assert_eq!(teacher.problem(), "Type a password for your recordings.");
    save("whale", "whale");
    assert_eq!(teacher.problem(), "The password needs at least 8 characters.");
    save("blue whale 7", "blue whale 8");
    assert_eq!(teacher.problem(), "The two passwords aren't the same. Type both again.");
    assert!(!handle.settings().recording.encrypt && teacher.kept_keys.get() == 0);
    save("blue whale 7", "blue whale 7");
    teacher.until("it is kept", || teacher.sheet() == SheetKind::None);
    assert!(handle.settings().recording.encrypt && handle.has_recording_key());
    assert_eq!(teacher.kept_keys.get(), 1);

    teacher.make_recordings(1);
    teacher.shows_recordings();
    assert!(window.get_recordings().row_data(0).unwrap().sealed);
    // Here it opens as usual.
    let player = teacher.watch(0);
    assert_eq!(player.get_state(), PlayerState::Ready);
    player.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);

    // Another PC doesn't have the key.
    handle.set_recording_keys(None, Vec::new());
    let path = teacher.path_of(0);
    let name = path.file_name().unwrap().to_str().unwrap();
    teacher.picks.replace(vec![path.clone()]);
    teacher.click("Open another…");
    assert_eq!(teacher.asked_for.borrow().as_slice(), [Wanted::Recording]);
    let player = teacher.player();
    assert_eq!((player.get_state(), player.get_heading()), (PlayerState::Locked, name.into()));
    let unlock = |password: &str| {
        teacher.press_in(&player, "Password of this recording");
        teacher.stage.on(&player).holding(Key::Control, |actor| actor.key("a"));
        teacher.stage.on(&player).type_text(password);
        teacher.key_in(&player, Key::Return);
        teacher.until("it has been tried", || !player.get_unlocking());
    };
    unlock("blue whale 8");
    assert_eq!(player.get_problem(), "That isn't the password of this recording.");
    unlock("blue whale 7");
    assert_eq!(
        (player.get_state(), player.get_heading()),
        (PlayerState::Ready, "LAB-01 (student1)".into())
    );
    // It isn't asked for again.
    player.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
    teacher.breathe();
    assert_eq!(teacher.watch(0).get_state(), PlayerState::Ready);
}

#[test]
fn the_teacher_chooses_how_recordings_are_made() {
    let Some((teacher, students)) = Teacher::with_recorder(2) else { return };
    let window = teacher.app.window();
    let settings = || teacher.handle().settings().recording;
    teacher.shows_recordings();
    teacher.click("Settings…");
    assert_eq!(teacher.sheet(), SheetKind::RecordSettings);
    teacher.click("JPEG pictures");
    teacher.click("Files");
    let folder = teacher.folder.path().join("Lessons");
    teacher.fill("Folder", "Lessons");
    teacher.click("Save");
    let problem = teacher.problem();
    assert!(problem.starts_with("Type the whole folder"), "{problem}");
    teacher.picks.replace(vec![folder.clone()]);
    teacher.click("Choose…");
    assert_eq!(teacher.asked_for.borrow().as_slice(), [Wanted::RecordingFolder]);
    assert_eq!(window.get_record_form().folder, folder.display().to_string().as_str());

    // Leaving asks once, then nothing has changed.
    teacher.click("Cancel");
    assert_eq!(teacher.problem(), "Your changes aren't saved. Cancel once more to drop them.");
    teacher.click("Cancel");
    assert_eq!(teacher.sheet(), SheetKind::Recordings);
    assert_eq!((settings().format, settings().folder), (RecordingFormat::Mp4, None));

    // As pictures, always, and without anybody asking for it.
    teacher.click("Settings…");
    assert_eq!(window.get_record_form().folder, "", "it begins with what applies");
    teacher.click("JPEG pictures");
    teacher.click("When");
    teacher.click("Always");
    teacher.click("Files");
    teacher.fill("Folder", &folder.display().to_string());
    teacher.click("Save");
    assert_eq!(teacher.sheet(), SheetKind::Recordings);
    assert_eq!(
        (settings().format, settings().when),
        (RecordingFormat::Pictures, RecordWhen::Always)
    );
    teacher.until("everyone is recorded", || students.iter().all(Student::is_recorded));
    let pictures = || {
        let all = teacher.handle().recordings().unwrap();
        let count = |path: &PathBuf| fs::read_dir(path).map_or(0, Iterator::count);
        all.iter()
            .filter(|it| it.entry.what == RecordedAs::Pictures && count(&it.entry.path) > 1)
            .count()
    };
    teacher.until("there are pictures of both", || pictures() == 2);
    assert!(teacher.path_of(0).starts_with(&folder));
    // Until the teacher stops it, and it stays stopped.
    teacher.click(STOP);
    teacher.until("nobody is recorded", || !students.iter().any(Student::is_recorded));
    std::thread::sleep(Duration::from_millis(1_200));
    teacher.breathe();
    assert_eq!(teacher.tapes(), [TapeState::None; 2]);
    // Single pictures play like a film.
    let player = teacher.watch(0);
    assert_eq!(player.get_state(), PlayerState::Ready);
    teacher.until("there is a picture", || player.get_picture().size().width > 0);
}

#[test]
fn a_full_drive_is_told_once_and_marked() {
    let Some((teacher, _students)) = Teacher::with_recorder(1) else { return };
    let window = teacher.app.window();
    teacher.free_space.store(1 << 20, Ordering::Relaxed);
    teacher.click(EVERYONE);
    teacher.until("it is marked", || teacher.tapes() == [TapeState::Problem]);
    assert!(teacher.toast().starts_with("Nothing is recorded there right now: "));
    assert_eq!(
        (teacher.record_chip(), window.get_record_warns()),
        ("Can't record LAB-01".into(), true)
    );
    teacher.click("Can't record LAB-01");
    let now: String = window.get_recording_now().into();
    assert!(now.starts_with("LAB-01 can't be recorded. "), "{now}");
    teacher.click(STOP);
    assert_eq!((teacher.record_chip(), window.get_record_warns()), (String::new(), false));
}

#[test]
fn a_close_up_can_be_recorded_and_a_running_copy_keeps_the_window_open() {
    let Some((teacher, students)) = Teacher::with_recorder(2) else { return };
    let look = teacher.look_at("LAB-01");
    assert!(!look.get_recorded() && look.get_state() == DeskState::Live);
    let press = |label: &str| {
        let (x, y) = centre(&look, label);
        teacher.stage.on(&look).click(x, y);
        teacher.breathe();
    };
    press("Record this screen");
    teacher.until("it is recorded", || look.get_recorded() && students[0].is_recorded());
    assert!(!students[1].is_recorded());
    std::thread::sleep(Duration::from_millis(500));
    press(STOP);
    teacher.until("it is over", || !look.get_recorded() && !students[0].is_recorded());

    teacher.shows_recordings();
    teacher.until("it is finished", || {
        teacher.handle().recordings().unwrap().iter().all(|it| it.entry.length.is_some())
    });
    teacher.shows_recordings();
    teacher.click(&teacher.about("Choose", 0));
    let copy = teacher.folder.path().join("Copy.mp4");
    teacher.save_as.replace(Some(copy.clone()));
    teacher.app.window().invoke_copy_recordings();
    teacher.app.pump();
    assert!(!teacher.app.may_close());
    assert_eq!(teacher.sheet(), SheetKind::StillGoing);
    let going: String = teacher.app.window().get_still_going().into();
    assert_eq!(going, "A copy of a recording is still being saved.");
    let text = format!("Saved {}", copy.display());
    teacher.until("it is saved", || teacher.toast() == text);
    assert!(teacher.app.may_close());
}
