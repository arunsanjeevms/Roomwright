//! Handing out files, finding and collecting work, and what is on its way.

use std::{
    fs,
    path::{Path, PathBuf},
};

use roomwright_console::{
    files::Wanted,
    ui::{DeskView, SheetKind, TransferRow, TransferStep},
};
use rw_proto::{
    Role,
    files::{Folder, Location},
};
use rw_student::{Deed, News};
use slint::{Model, platform::Key};

use crate::teacher::{Student, Teacher};

const NOBODY: &str = "Nobody who is chosen is connected right now.";

fn documents(below: &str) -> Location {
    Location { folder: Folder::Documents, below: below.into() }
}

impl Student {
    fn documents(&self, below: &str) -> Vec<String> {
        self.pc.files().list(&documents(below))
    }

    fn has_heard_of(&self, deed: &Deed) -> bool {
        self.pc.news().contains(&News { from: "Ms Okonkwo".into(), deed: deed.clone() })
    }
}

impl Teacher {
    /// A file that the teacher has made for this lesson.
    fn own_file(&self, name: &str, size: usize) -> PathBuf {
        let file = self.folder.path().join("Lesson").join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, vec![b'x'; size]).unwrap();
        file
    }

    /// Picks these in the next dialog that Windows would show.
    fn will_pick(&self, paths: &[&Path]) {
        *self.picks.borrow_mut() = paths.iter().map(|path| path.to_path_buf()).collect();
    }

    /// What is about to be handed out, with its size.
    fn items(&self) -> Vec<(String, String)> {
        let items = self.app.window().get_items();
        items.iter().map(|item| (item.name.into(), item.note.into())).collect()
    }

    pub fn problem(&self) -> String {
        self.app.window().get_problem().into()
    }

    /// The students in the dialog about a transfer.
    fn pcs(&self) -> Vec<TransferRow> {
        self.app.window().get_transfer_pcs().iter().collect()
    }

    fn step(&self, pc: &str) -> TransferStep {
        self.pcs().into_iter().find(|row| row.name == pc).unwrap().step
    }

    fn transfer_note(&self) -> String {
        self.app.window().get_transfer().note.into()
    }

    /// What the search has found: students, with their files if they are shown.
    fn found(&self) -> Vec<(String, String)> {
        let found = self.app.window().get_found_files();
        found.iter().map(|row| (row.name.into(), row.note.into())).collect()
    }

    fn found_note(&self) -> String {
        self.app.window().get_found_note().into()
    }

    fn look_for(&self, names: &str) {
        self.fill("Names to look for", names);
        self.main().key(Key::Return);
        self.until("everyone has answered", || {
            let window = self.app.window();
            window.get_searched_files() && !window.get_searching_files()
        });
    }

    pub fn logged(&self) -> Vec<String> {
        let window = self.app.window();
        window.invoke_open(SheetKind::ActionLog);
        window.get_action_log().iter().map(|row| row.action.into()).collect()
    }
}

#[test]
fn files_are_handed_out_and_the_next_time_begins_the_same() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    teacher.click("Hand out…");
    assert_eq!(teacher.sheet(), SheetKind::HandOut);
    teacher.click("Hand out");
    assert_eq!(teacher.problem(), "Choose a file or folder to hand out.");

    let (plan, map) =
        (teacher.own_file("Plan.txt", 3 << 10), teacher.own_file("Map.png", 40 << 10));
    teacher.will_pick(&[&plan, &map]);
    teacher.click("Add files…");
    assert_eq!(*teacher.asked_for.borrow(), [Wanted::Files]);
    assert_eq!(teacher.problem(), "");
    let both = [("Plan.txt".into(), "3.0 KB".into()), ("Map.png".into(), "40 KB".into())];
    teacher.until("they are measured", || teacher.items() == both);
    assert_eq!(window.get_items_total(), "2 files, 43 KB");
    teacher.click("Add files…");
    assert_eq!(teacher.items().len(), 2, "nothing is there twice");
    let photos = teacher.own_file(r"Photos\River.jpg", 2 << 10);
    teacher.own_file(r"Photos\More\Bridge.jpg", 1 << 10);
    teacher.will_pick(&[photos.parent().unwrap()]);
    teacher.click("Add a folder…");
    let folder = ("Photos".into(), "2 files, 3.0 KB".into());
    teacher.until("it is measured", || teacher.items().last() == Some(&folder));
    teacher.click("Take Map.png off the list");
    assert_eq!(teacher.items(), [("Plan.txt".into(), "3.0 KB".into()), folder]);

    teacher.fill("Folder inside it", "Homework/Week 3");
    teacher.click("Hand out");
    assert_eq!(teacher.sheet(), SheetKind::Transfer);
    assert!(window.get_transfer().place.ends_with(r"Documents\Homework\Week 3"));
    teacher.until("it has arrived", || teacher.transfer_note() == "All 2 students have them");
    assert_eq!(teacher.step("LAB-02"), TransferStep::Done);
    assert_eq!(teacher.pcs()[0].note, "Has all 3 files");
    for student in &students {
        assert_eq!(student.documents(r"Homework\Week 3"), ["Photos", "Plan.txt"]);
        assert_eq!(student.documents(r"Homework\Week 3\Photos\More"), ["Bridge.jpg"]);
        let received = Deed::Received {
            name: "Plan.txt".into(),
            count: 3,
            folder: r"Documents\Homework\Week 3".into(),
            opened: false,
        };
        teacher.until("the student knows", || student.has_heard_of(&received));
    }

    // It stays in the panel for as long as the lesson lasts.
    teacher.main().key(Key::Escape);
    assert_eq!(teacher.sheet(), SheetKind::None);
    teacher.click("Handed out Plan.txt and 1 more, 3 files");
    assert_eq!(teacher.sheet(), SheetKind::Transfer);
    teacher.main().key(Key::Escape);

    // Next time, only the files have to be chosen.
    teacher.click("Hand out…");
    let as_before = window.get_hand_out_as();
    assert_eq!((as_before.folder, as_before.below.as_str()), (1, r"Homework\Week 3"));
    assert_eq!((as_before.if_there, as_before.then), (0, 0));
    assert!(teacher.items().is_empty());
    teacher.main().key(Key::Escape);
    let log = teacher.logged();
    assert!(log.iter().any(|row| row.starts_with("Handed out files: Plan.txt")), "{log:?}");
    teacher.close();
}

#[test]
fn a_file_can_open_by_itself_but_a_folder_is_only_shown() {
    let (teacher, students) = Teacher::with_class(2);
    let opened = |student: &Student| -> Vec<String> {
        let opened = student.pc.files().opened();
        opened.iter().map(|path| path.file_name().unwrap().display().to_string()).collect()
    };
    let map = teacher.own_file(r"Maps\Valley.png", 5 << 10);
    teacher.click("LAB-02");
    teacher.click("Hand out…");
    teacher.will_pick(&[&map]);
    teacher.click("Add files…");
    teacher.pick("When everything is there", 1);
    teacher.click("Hand out");
    teacher.until("it is open", || opened(&students[1]) == ["Valley.png"]);
    teacher.until("the teacher knows", || teacher.transfer_note() == "LAB-02: has it");
    teacher.main().key(Key::Escape);

    // What was chosen last is still chosen, although it can't be done with a folder.
    teacher.click("Hand out…");
    teacher.will_pick(&[map.parent().unwrap()]);
    teacher.click("Add a folder…");
    teacher.click("Hand out");
    teacher.until("the folder is shown", || opened(&students[1]) == ["Valley.png", "Documents"]);
    assert_eq!(students[1].documents("Maps"), ["Valley.png"]);
    assert!(students[0].documents("").is_empty());
    assert!(opened(&students[0]).is_empty());
    teacher.close();
}

#[test]
fn places_that_cant_be_are_explained() {
    let (teacher, students) = Teacher::with_class(1);
    let plan = teacher.own_file("Plan.txt", 100);
    teacher.will_pick(&[&plan]);
    teacher.click("Hand out…");
    teacher.click("Add files…");
    teacher.fill("Folder inside it", "Week 3?");
    teacher.click("Hand out");
    assert!(teacher.problem().starts_with("Windows can't have a folder with this name."));
    teacher.pick("Folder on their PCs", 6);
    teacher.fill("Full path of the folder", "Lessons");
    teacher.click("Hand out");
    assert_eq!(teacher.problem(), r"Type the full path of the folder, such as D:\Lessons.");
    assert_eq!(teacher.sheet(), SheetKind::HandOut);
    teacher.fill("Full path of the folder", r"D:\Lessons");
    teacher.click("Hand out");
    teacher.until("it has arrived", || teacher.transfer_note() == "LAB-01: has it");
    let lessons = Location { folder: Folder::Other(r"D:\Lessons".into()), below: String::new() };
    assert_eq!(students[0].pc.files().list(&lessons), ["Plan.txt"]);

    // Someone has left in the meantime.
    teacher.main().key(Key::Escape);
    teacher.click("Hand out…");
    teacher.click("Add files…");
    let [student] = <[Student; 1]>::try_from(students).ok().unwrap();
    teacher.runtime.block_on(student.node.stop());
    teacher.until("nobody is there", || teacher.app.window().get_audience().count == 0);
    teacher.click("Hand out");
    assert_eq!(teacher.problem(), NOBODY);
    teacher.close();
}

#[test]
fn files_can_be_stopped_and_sent_after_all() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    // Slow enough to be on its way all the time, and then quick, also on a busy PC.
    let film = teacher.own_file("Film.mp4", 1 << 20);
    teacher.handle().set_speed_limit(Some(20 << 10));
    teacher.will_pick(&[&film]);
    teacher.click("Hand out…");
    teacher.click("Add files…");
    teacher.click("Hand out");
    let is_moving = |desk: DeskView| desk.moving >= 0.0;
    teacher.until("the board shows it", || teacher.desks().into_iter().all(is_moving));
    assert_eq!(teacher.step("LAB-01"), TransferStep::Moving);
    assert_eq!(teacher.transfer_note(), "0 of 2 students have it");
    assert_eq!(window.get_moving().heading, "Handing out Film.mp4");

    // The button belongs to the last student in the list.
    teacher.click("Stop");
    teacher.until("one has stopped", || teacher.step("LAB-02") == TransferStep::Stopped);
    assert_eq!(teacher.step("LAB-01"), TransferStep::Moving);
    teacher.until("the board shows it", || !is_moving(teacher.desks().remove(1)));
    teacher.click("Try again");
    teacher.until("it goes on", || teacher.step("LAB-02") == TransferStep::Moving);

    // Without the dialog, the bar at the bottom says that something is on its way.
    teacher.main().key(Key::Escape);
    assert_eq!(teacher.sheet(), SheetKind::None);
    teacher.click("Handing out Film.mp4");
    assert_eq!(teacher.sheet(), SheetKind::Transfer);
    teacher.click("Stop all");
    teacher.until("all have stopped", || {
        teacher.pcs().iter().all(|row| row.step == TransferStep::Stopped)
    });
    assert_eq!(window.get_moving().id, "");
    assert!(students.iter().all(|student| student.documents("").is_empty()));

    // Whoever closes the dialog is told when it's over.
    teacher.click("Try all again");
    teacher.until("it goes on", || teacher.step("LAB-01") == TransferStep::Moving);
    teacher.main().key(Key::Escape);
    teacher.handle().set_speed_limit(None);
    teacher.until("the teacher is told", || teacher.toast() == "All 2 students have Film.mp4 now");
    for student in &students {
        assert_eq!(student.documents(""), ["Film.mp4"]);
    }
    assert!(!teacher.desks().into_iter().any(is_moving));

    // The limit is for everything, and is kept.
    teacher.click("Handed out Film.mp4");
    teacher.pick("Speed for all files", 6);
    assert_eq!(teacher.handle().settings().files.fastest, Some(500));
    teacher.main().key(Key::Escape);
    teacher.click("Handed out Film.mp4");
    assert_eq!(window.get_transfer_speed(), 6);
    teacher.close();
}

#[test]
fn closing_asks_first_while_files_are_on_their_way() {
    let (teacher, _students) = Teacher::with_class(1);
    assert!(teacher.app.may_close());
    let film = teacher.own_file("Film.mp4", 3 << 20);
    teacher.handle().set_speed_limit(Some(100 << 10));
    teacher.will_pick(&[&film]);
    teacher.click("Hand out…");
    teacher.click("Add files…");
    teacher.click("Hand out");
    teacher.until("it is on its way", || teacher.step("LAB-01") == TransferStep::Moving);
    assert!(!teacher.app.may_close());
    assert_eq!(teacher.sheet(), SheetKind::StillGoing);
    let what = teacher.app.window().get_still_going();
    assert!(what.starts_with("Handing out Film.mp4. LAB-01: "), "{what}");
    teacher.click("Keep it open");
    assert_eq!(teacher.sheet(), SheetKind::None);
    // Signing out closes the console as well. Whoever stays doesn't sign out later.
    teacher.app.window().invoke_sign_out();
    assert!(teacher.app.signs_out());
    assert_eq!(teacher.sheet(), SheetKind::StillGoing);
    teacher.click("Keep it open");
    assert!(!teacher.app.signs_out() && teacher.sheet() == SheetKind::None);

    teacher.click("Handing out Film.mp4");
    teacher.click("Stop all");
    teacher.until("it has stopped", || teacher.step("LAB-01") == TransferStep::Stopped);
    assert!(teacher.app.may_close());
    teacher.close();
}

#[test]
fn dropped_files_need_somebody_to_go_to() {
    let teacher = Teacher::new();
    let plan = teacher.own_file("Plan.txt", 100);
    teacher.app.dropped(vec![plan]);
    assert_eq!(teacher.toast(), NOBODY);
    assert_eq!(teacher.sheet(), SheetKind::None);
    teacher.close();
}

#[test]
fn files_can_be_dropped_onto_the_window() {
    let (teacher, _students) = Teacher::with_class(1);
    let (plan, map) = (teacher.own_file("Plan.txt", 100), teacher.own_file("Map.png", 200));
    teacher.app.hovering(true);
    assert!(teacher.app.window().get_dropping());
    teacher.app.dropped(vec![plan]);
    assert!(!teacher.app.window().get_dropping());
    assert_eq!(teacher.sheet(), SheetKind::HandOut);
    // Windows hands over one file after the other.
    teacher.app.dropped(vec![map]);
    let both = [("Plan.txt".into(), "100 bytes".into()), ("Map.png".into(), "200 bytes".into())];
    teacher.until("both are there", || teacher.items() == both);
    teacher.main().key(Key::Escape);

    teacher.app.window().invoke_open(SheetKind::Settings);
    let late = teacher.own_file("Late.txt", 100);
    teacher.app.dropped(vec![late]);
    assert_eq!(teacher.toast(), "Close the dialog first, then drop the files again");
    assert_eq!(teacher.sheet(), SheetKind::Settings);
    teacher.close();
}

#[test]
fn work_is_found_and_collected() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    let homework = documents("Homework");
    for (student, text) in students.iter().zip(["Rain", "Clouds, and what they are made of"]) {
        student.pc.files().put(&homework, "Essay.txt", text).unwrap();
        student.pc.files().put(&homework, "Game.exe", "not this").unwrap();
    }
    students[1].pc.files().put(&documents(""), "Notes.txt", "Clouds").unwrap();

    teacher.click("Collect…");
    assert_eq!(teacher.sheet(), SheetKind::Collect);
    assert!(!window.get_searched_files());
    teacher.look_for("*.txt");
    let everyone = [
        ("LAB-01".into(), "Essay.txt".into()),
        ("LAB-02".into(), "Essay.txt and Notes.txt".into()),
    ];
    assert_eq!(teacher.found(), everyone);
    assert_eq!(teacher.found_note(), "3 files from all 2 students, 43 bytes.");
    assert_eq!(window.get_found_chosen(), 3);
    let looked = Deed::LookedFor { what: "*.txt".into(), folder: "Documents".into() };
    teacher.until("the student knows", || students[0].has_heard_of(&looked));

    // One of them isn't wanted.
    teacher.click("Show the files of LAB-02");
    assert_eq!(teacher.found()[3].0, "Notes.txt");
    assert!(teacher.found()[2].1.starts_with("Homework"), "{:?}", teacher.found());
    teacher.click("Notes.txt");
    assert_eq!(window.get_found_chosen(), 2);
    teacher.click("Hide the files of LAB-02");
    assert_eq!(teacher.found(), everyone);
    teacher.click("All files of LAB-01");
    assert_eq!(window.get_found_chosen(), 1);
    teacher.click("All files of LAB-01");
    teacher.click("Collect 2 files");
    teacher.until("they are here", || teacher.transfer_note() == "From all 2 students");
    assert_eq!(teacher.sheet(), SheetKind::Transfer);
    let place = window.get_transfer().place;
    assert!(place.starts_with(r"From Documents into Documents\Collected files\"), "{place}");
    teacher.click("Open the folder");
    let [folder] = <[PathBuf; 1]>::try_from(teacher.shown_folders.take()).unwrap();
    assert_eq!(folder.parent().unwrap(), teacher.folder.path().join(r"Documents\Collected files"));
    let second = folder.join(r"LAB-02\Homework\Essay.txt");
    assert_eq!(fs::read_to_string(second).unwrap(), "Clouds, and what they are made of");
    assert!(folder.join(r"LAB-01\Homework\Essay.txt").exists());
    assert!(!folder.join(r"LAB-02\Notes.txt").exists());
    let collected =
        Deed::Collected { name: "Essay.txt".into(), count: 1, folder: "Documents".into() };
    teacher.until("the student knows", || students[0].has_heard_of(&collected));
    teacher.main().key(Key::Escape);

    // Names from before can be used again.
    teacher.click("Collect…");
    assert_eq!(window.get_search_for().names, "*.txt");
    assert!(teacher.found().is_empty());
    teacher.look_for("poem");
    assert_eq!(teacher.found_note(), "Nobody has a file like that there.");
    teacher.pick("Use names from before", 1);
    teacher.click("Look again");
    teacher.until("they are found again", || teacher.found() == everyone);
    teacher.close();
}

#[test]
fn collected_files_go_where_the_teacher_wants() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    for student in &students {
        student.pc.files().put(&documents(""), "Essay.txt", "Rain").unwrap();
    }
    let mine = teacher.folder.path().join("My class");
    fs::create_dir(&mine).unwrap();
    teacher.click("Collect…");
    teacher.look_for("");
    let places =
        || -> Vec<String> { window.get_collect_places().iter().map(String::from).collect() };
    let documents = "A new folder in Documents";
    assert_eq!(places(), [documents, "Another folder…"]);
    // Nothing was picked in the dialog that Windows shows.
    teacher.pick("Save in", 1);
    assert_eq!(*teacher.asked_for.borrow(), [Wanted::Place]);
    assert_eq!(window.get_collect_place(), 0);
    teacher.will_pick(&[&mine]);
    teacher.pick("Save in", 1);
    let named = mine.display().to_string();
    assert_eq!(places(), [documents, &*named, "Another folder…"]);
    assert_eq!(window.get_collect_place(), 1);
    teacher.pick("How to keep them apart", 1);
    teacher.click("Collect 2 files");
    teacher.until("they are here", || teacher.transfer_note() == "From all 2 students");
    let mut names: Vec<_> =
        fs::read_dir(&mine).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    names.sort();
    assert_eq!(names, ["LAB-01 - Essay.txt", "LAB-02 - Essay.txt"]);
    teacher.main().key(Key::Escape);
    teacher.click("Collect…");
    assert_eq!((window.get_collect_place(), window.get_collect_sorting()), (1, 1));
    teacher.close();
}

#[test]
fn not_everyone_may_delete_files() {
    let (teacher, students) = Teacher::with_class(1);
    students[0].pc.files().put(&documents(""), "Game.exe", "not here").unwrap();
    teacher.click("Collect…");
    teacher.look_for("");
    assert_eq!(teacher.found().len(), 2, "one student's files are shown at once");
    assert!(!teacher.sees("Delete…"));
    teacher.close();
}

#[test]
fn administrators_delete_files() {
    let (teacher, students) = Teacher::with_class_as(Role::Admin, 2);
    for student in &students {
        student.pc.files().put(&documents(""), "Game.exe", "not here").unwrap();
    }
    students[1].pc.files().put(&documents(""), "Essay.txt", "Rain").unwrap();
    students[1].pc.files().take_bin_away();
    teacher.click("Collect…");
    teacher.look_for("game");
    teacher.click("Delete…");
    teacher.click("Keep them");
    assert!(!teacher.sees("Keep them"));
    assert_eq!(students[0].documents(""), ["Game.exe"]);
    teacher.click("Delete…");
    teacher.click("Delete");
    let note = "1 file is in the Recycle Bin now. It didn't work for LAB-02: Game.exe: there is no \
                Recycle Bin on this drive";
    teacher.until("it is done", || teacher.found_note() == note);
    assert_eq!(teacher.found()[0], ("LAB-01".into(), "Nothing found".into()));
    assert_eq!(teacher.found()[1], ("LAB-02".into(), "Game.exe".into()));
    assert_eq!(students[0].pc.files().recycled(), ["Game.exe"]);
    assert_eq!(students[1].documents(""), ["Essay.txt", "Game.exe"]);
    let deleted = Deed::Deleted { name: "Game.exe".into(), count: 1, folder: "Documents".into() };
    teacher.until("the student knows", || students[0].has_heard_of(&deleted));
    teacher.close();
}
