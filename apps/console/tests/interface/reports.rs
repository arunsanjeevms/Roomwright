//! Reports about how the PCs are used, and the choice of what they note.

use std::{fs, time::Duration};

use i_slint_backend_testing::ElementHandle;
use jiff::Timestamp;
use roomwright_console::ui::{ReportState, ReportsWindow, SheetKind};
use rw_link::EnrolmentFile;
use rw_proto::{Role, SiteDetail, UsageSettings};
use slint::{ComponentHandle, Model, SharedString, platform::Key};

use crate::teacher::{Student, Teacher, centre};

const NOTED: UsageSettings =
    UsageSettings { programs: true, sites: SiteDetail::Names, processes: false, keep_days: 30 };

impl Teacher {
    /// Opens the window the way a teacher does.
    pub fn reports(&self) -> ReportsWindow {
        self.with_control("u");
        let reports = self.app.reports_window().expect("the window is open");
        self.stage.show(&reports, 1120.0, 780.0, 1.0).unwrap();
        self.answered(&reports);
        reports
    }

    fn answered(&self, reports: &ReportsWindow) {
        self.until("there is an answer", || !reports.get_busy());
    }

    pub fn press(&self, reports: &ReportsWindow, label: &str) {
        let (x, y) = centre(reports, label);
        self.stage.on(reports).click(x, y);
        self.breathe();
    }

    pub fn reads(&self, reports: &ReportsWindow, label: &str) -> bool {
        self.stage.on(reports).picture().unwrap();
        ElementHandle::find_by_accessible_label(reports, label).next().is_some()
    }

    /// Takes the option with these words in one of the lists.
    pub fn take(&self, reports: &ReportsWindow, list: &str, option: &str) {
        let options = match list {
            "When" => reports.get_periods(),
            "Whose PCs" => reports.get_groups(),
            "What each row is" => reports.get_ways(),
            other => panic!("there is no list {other:?}"),
        };
        let index = options.iter().position(|it| it == option).expect("there is such an option");
        let (x, y) = centre(reports, list);
        let actor = self.stage.on(reports);
        actor.click(x, y);
        actor.click(x, y + 17.0 + 8.0 + 32.0 * (index as f32 + 0.5));
        self.breathe();
    }

    fn write(&self, reports: &ReportsWindow, field: &str, text: &str) {
        self.press(reports, field);
        let actor = self.stage.on(reports);
        actor.holding(Key::Control, |actor| actor.key("a"));
        actor.key(Key::Delete);
        actor.type_text(text);
    }

    /// Lets a minute pass on every PC, again and again, until the report is like this.
    fn until_noted(
        &self,
        students: &[Student],
        reports: &ReportsWindow,
        what: &str,
        check: impl Fn(&[String]) -> bool,
    ) {
        self.until(what, || {
            for student in students {
                student.pc.let_pass(Duration::from_secs(61));
            }
            self.handle().collect_usage();
            std::thread::sleep(Duration::from_millis(40));
            check(&first_cells(reports))
        });
    }
}

/// The first cell of every row that can be seen.
pub fn first_cells(reports: &ReportsWindow) -> Vec<String> {
    if reports.get_state() != ReportState::Ready {
        return Vec::new();
    }
    reports.get_rows().iter().map(|row| row.cells.row_data(0).unwrap().into()).collect()
}

fn titles(reports: &ReportsWindow) -> Vec<SharedString> {
    reports.get_columns().iter().map(|column| column.title).collect()
}

#[test]
fn nothing_is_noted_before_somebody_has_chosen() {
    let (teacher, students) = Teacher::with_class_as(Role::Admin, 2);
    let reports = teacher.reports();
    assert_eq!(reports.get_state(), ReportState::NeverAsked);
    assert_eq!(reports.get_noted(), "This console asks for no notes");
    assert!(teacher.reads(&reports, "The PCs don't keep notes yet"));
    assert!(students.iter().all(|student| student.pc.scene().notes.is_none()));

    // Looking at the choice doesn't decide anything.
    teacher.press(&reports, "Choose what to note…");
    assert!(reports.get_choosing() && teacher.reads(&reports, "Every page"));
    teacher.press(&reports, "Cancel");
    assert_eq!((reports.get_choosing(), teacher.handle().settings().reports.notes), (false, None));

    teacher.press(&reports, "What the PCs note…");
    assert_eq!((reports.get_only_names(), reports.get_not_ours()), (2, 0));
    assert!(!teacher.reads(
        &reports,
        "2 PCs note only names of websites. Their enrolment files don't allow more."
    ));
    teacher.press(&reports, "Every page");
    assert!(teacher.reads(
        &reports,
        "2 PCs note only names of websites. Their enrolment files don't allow more."
    ));
    teacher.press(&reports, "Only names");
    teacher.press(&reports, "Save");
    assert_eq!(teacher.handle().settings().reports.notes, Some(NOTED));
    assert_eq!(reports.get_toast(), "The PCs note programs and names of websites");
    teacher.until("every student knows", || {
        students.iter().all(|s| s.pc.scene().notes.is_some_and(|notes| notes.settings == NOTED))
    });
    teacher.until("every PC has heard of it", || {
        reports.get_noted() == "The PCs note programs and names of websites"
    });

    // The window fills by itself once there is something to show.
    teacher.take(&reports, "When", "All notes");
    teacher.until_noted(&students, &reports, "Writer is there", |rows| rows == ["Writer"]);
    assert_eq!((reports.get_state(), reports.get_note()), (ReportState::Ready, "1 program".into()));
    let row = reports.get_rows().row_data(0).unwrap();
    assert!(
        row.words.starts_with("Program: Writer, File: writer.exe, In front: "),
        "{}",
        row.words
    );
    assert_eq!((row.bar, titles(&reports)[2].as_str()), (1.0, "In front"));
    teacher.close();
}

#[test]
fn reports_are_sorted_looked_through_and_saved() {
    let (teacher, students) = Teacher::with_class_as(Role::Admin, 2);
    teacher.handle().set_usage(NOTED, 90).unwrap();
    students[0].pc.open_page("https://atlas.example/rivers", "Rivers");
    let reports = teacher.reports();
    teacher.take(&reports, "When", "All notes");
    teacher.until_noted(&students, &reports, "two programs", |rows| rows.len() == 2);
    students[1].pc.open_program("Star Hopper", "starhopper.exe");
    teacher.until_noted(&students, &reports, "the game", |rows| rows.len() == 3);
    // From now on nothing changes any more.
    teacher.handle().set_usage(UsageSettings::default(), 90).unwrap();
    teacher.until("they stop", || students.iter().all(|s| s.pc.scene().notes.is_none()));
    teacher.breathe();

    // Names go from A to Z first, and then the other way.
    teacher.press(&reports, "Sort by Program");
    assert_eq!(first_cells(&reports), ["Browser", "Star Hopper", "Writer"]);
    teacher.press(&reports, "Sorted by Program, the smallest first");
    assert_eq!(first_cells(&reports), ["Writer", "Star Hopper", "Browser"]);
    teacher.press(&reports, "Sort by In front");
    let bars: Vec<f32> = reports.get_rows().iter().map(|row| row.bar).collect();
    assert!(bars[0] == 1.0 && bars.is_sorted_by(|one, other| one >= other), "{bars:?}");

    teacher.write(&reports, "Look for", "star");
    teacher.until("only the game is left", || first_cells(&reports) == ["Star Hopper"]);
    teacher.take(&reports, "What each row is", "By student");
    teacher.until("it is by student", || first_cells(&reports) == ["student2"]);
    // Another subject goes on in the same way, if it can.
    teacher.write(&reports, "Look for", " ");
    teacher.press(&reports, "Websites");
    teacher.until("the websites are there", || first_cells(&reports) == ["student1"]);
    assert_eq!(titles(&reports)[0], "Student");
    teacher.press(&reports, "Everything that ran");
    teacher.until("nothing like that is noted", || reports.get_state() == ReportState::Empty);
    assert_eq!(reports.get_way(), 0);

    // Files have what is on show, in the same order.
    teacher.press(&reports, "Programs");
    teacher.until("the programs are back", || reports.get_rows().row_count() == 3);
    teacher.press(&reports, "Sort by Program");
    let folder = tempfile::tempdir().unwrap();
    let csv = folder.path().join("Programs.csv");
    *teacher.save_as.borrow_mut() = Some(csv.clone());
    teacher.press(&reports, "Save as CSV…");
    teacher.until("it is written", || reports.get_toast().starts_with("Saved "));
    let text = fs::read_to_string(&csv).unwrap();
    let names: Vec<&str> =
        text.lines().skip(1).map(|line| line.split(',').next().unwrap()).collect();
    assert_eq!(names, ["Browser", "Star Hopper", "Writer"]);
    let workbook = folder.path().join("Programs.xlsx");
    *teacher.save_as.borrow_mut() = Some(workbook.clone());
    teacher.press(&reports, "Save for Excel…");
    teacher.until("the workbook is written", || workbook.exists());
    assert!(fs::read(&workbook).unwrap().starts_with(b"PK"));
    // A folder that isn't there is a sentence and not a crash.
    *teacher.save_as.borrow_mut() = Some(folder.path().join("away").join("Programs.csv"));
    teacher.press(&reports, "Save as CSV…");
    teacher.until("it says why", || reports.get_toast().starts_with("The report wasn't saved: "));
    teacher.close();
}

#[test]
fn a_report_is_about_certain_pcs_and_days() {
    let (teacher, students) = Teacher::with_class_as(Role::Admin, 2);
    teacher.click("LAB-02");
    teacher.with_control("g");
    teacher.fill("Group", "Year 8 / Set 2");
    teacher.main().key(Key::Return);
    teacher.main().key(Key::Escape);
    teacher.handle().set_usage(NOTED, 90).unwrap();
    let reports = teacher.reports();
    teacher.take(&reports, "When", "All notes");
    teacher.take(&reports, "What each row is", "By PC");
    teacher.until_noted(&students, &reports, "both PCs", |rows| rows.len() == 2);
    let groups: Vec<SharedString> = reports.get_groups().iter().collect();
    assert_eq!(groups, ["All PCs", "Those chosen in the room", "Year 8", "Year 8 / Set 2"]);
    teacher.take(&reports, "Whose PCs", "Year 8");
    teacher.until("one PC is left", || first_cells(&reports) == ["LAB-02"]);
    teacher.click("LAB-01");
    teacher.take(&reports, "Whose PCs", "Those chosen in the room");
    teacher.until("it is the chosen one", || first_cells(&reports) == ["LAB-01"]);

    // Days can be typed. Until both make sense, there is no report.
    teacher.take(&reports, "When", "Certain days…");
    teacher.until("a day is missing", || reports.get_state() == ReportState::Empty);
    teacher.write(&reports, "First day", "soon");
    teacher.until("that is no day", || reports.get_from_wrong());
    teacher.write(&reports, "First day", "2026-01-01");
    teacher.write(&reports, "Last day", "2025-01-01");
    teacher.until("the end is before the beginning", || reports.get_until_wrong());
    assert!(!reports.get_from_wrong());
    teacher.write(&reports, "Last day", "2999-12-31");
    teacher.until("that is a report", || first_cells(&reports) == ["LAB-01"]);
    assert!(!reports.get_until_wrong());
    teacher.write(&reports, "Last day", "2026-01-02");
    teacher.until("nothing was noted then", || reports.get_state() == ReportState::Empty);
    assert!(teacher.reads(&reports, "No notes like these"));
    teacher.close();
}

#[test]
fn deleting_all_notes_takes_two_clicks() {
    let (teacher, students) = Teacher::with_class_as(Role::Admin, 1);
    teacher.handle().set_usage(NOTED, 90).unwrap();
    let reports = teacher.reports();
    teacher.take(&reports, "When", "All notes");
    teacher.until_noted(&students, &reports, "Writer is there", |rows| rows == ["Writer"]);
    teacher.handle().set_usage(UsageSettings::default(), 90).unwrap();
    teacher.until("it stops", || students[0].pc.scene().notes.is_none());

    teacher.press(&reports, "What the PCs note…");
    teacher.press(&reports, "Delete all notes…");
    assert!(teacher.handle().has_usage());
    teacher.press(&reports, "Delete them for good");
    teacher.until("they are gone", || !reports.get_choosing() && !teacher.handle().has_usage());
    teacher.until("the window knows", || reports.get_state() == ReportState::NeverAsked);
    teacher.until("the PC has heard of it", || {
        teacher.handle().settings().reports.to_forget.is_empty()
    });

    // A closed window comes back in one piece.
    reports.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
    teacher.breathe();
    assert!(teacher.app.reports_window().is_none());
    let raised = teacher.raised.get();
    let reports = teacher.reports();
    assert_eq!((reports.get_state(), teacher.raised.get()), (ReportState::NeverAsked, raised));
    teacher.with_control("u");
    assert_eq!(teacher.raised.get(), raised + 1);
    teacher.close();
}

#[test]
fn consoles_for_teachers_are_told_that_they_cant_decide() {
    let (teacher, students) = Teacher::with_class(1);
    let reports = teacher.reports();
    teacher.press(&reports, "Choose what to note…");
    let words = "1 PC won't change. It needs an enrolment file for administrators.";
    assert!(teacher.reads(&reports, words));
    teacher.press(&reports, "Save");
    teacher.breathe();
    assert!(students[0].pc.scene().notes.is_none());
    // Nobody waits for it.
    assert_eq!(reports.get_noted(), "The PCs note programs and names of websites");
    assert!(!teacher.toast().contains("It didn't work"), "{}", teacher.toast());
    teacher.close();
}

#[test]
fn an_enrolment_file_says_what_teachers_may_do_beyond_the_usual() {
    let teacher = Teacher::new();
    let path = teacher.folder.path().join("Lab.rwenrol");
    *teacher.save_as.borrow_mut() = Some(path.clone());
    let made = || {
        let text = fs::read_to_string(&path).unwrap();
        EnrolmentFile::from_text(&text, Timestamp::now()).unwrap()
    };
    teacher.app.window().invoke_open(SheetKind::AddPcs);
    let words = "Reports may name every web page";
    assert!(!teacher.sees(words));
    teacher.pick("What this console may do", 2);
    teacher.click("Save file…");
    assert_eq!((made().role, made().may_note_pages), (Role::Admin, false));
    teacher.click(words);
    teacher.click("Save file…");
    assert!(made().may_note_pages);
    // Whoever may not decide what is noted can't allow it by accident either.
    teacher.pick("What this console may do", 1);
    teacher.click("Save file…");
    assert_eq!((made().role, made().may_note_pages), (Role::Teacher, false));

    // Cameras are nothing that anybody can be asked for by accident either.
    let words = "Teachers may ask students to switch their camera on";
    assert!(!made().may_ask_for_camera);
    teacher.click(words);
    teacher.click("Save file…");
    assert!(made().may_ask_for_camera);
    teacher.pick("What this console may do", 0);
    assert!(!teacher.sees(words));
    teacher.click("Save file…");
    assert_eq!((made().role, made().may_ask_for_camera), (Role::Viewer, false));
    teacher.close();
}
