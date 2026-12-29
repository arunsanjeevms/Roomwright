//! Rules: choosing them, writing them, and what students and the teacher see of them.

use std::fs;

use roomwright_console::{
    files::Wanted,
    ui::{NeedKind, SheetKind},
};
use rw_policy::{
    apps::{AppPattern, AppPolicy, ListMode},
    limits::{DailyLimit, LimitAction},
    ruleset::{DeviceRules, Percent, RuleSet, ScreenRules, SoundRule},
    schedule::{DaySet, Weekday, WeeklySchedule, WeeklyWindow},
    sites::{OnBlock, SitePattern, SitePolicy},
};
use rw_proto::Role;
use rw_student::{Deed, MachineRules};
use slint::{Model, platform::Key};

use crate::teacher::{Student, Teacher};

const PROGRAMS: &str = "Programs, one on each line";
const WEBSITES: &str = "Websites, one on each line";
const PASSWORD: &str = "Your password for more time";

impl Student {
    /// The name of the rules that apply here, as the student sees it.
    fn rules(&self) -> Option<String> {
        self.pc.scene().rules.map(|rules| rules.name)
    }

    fn has_heard(&self, check: impl Fn(&Deed) -> bool) -> bool {
        self.pc.news().iter().any(|news| check(&news.deed))
    }

    fn is_offline(&self) -> bool {
        self.pc.enforced().block_internet
    }
}

impl Teacher {
    fn set_names(&self) -> Vec<String> {
        self.app.window().get_rule_sets().iter().map(|row| row.name.into()).collect()
    }

    fn set(&self, name: &str) -> Option<RuleSet> {
        self.handle().settings().rules.sets.into_iter().find(|set| set.name == name)
    }

    /// Which set the dialog would use.
    fn chosen_set(&self) -> String {
        self.set_names()[self.app.window().get_rule_set() as usize].clone()
    }

    /// What the wrong thing is called, and which part of the dialog is open for it.
    fn problem_at(&self) -> (i32, String) {
        (self.app.window().get_rules_tab(), self.problem())
    }

    fn list_note(&self) -> String {
        self.app.window().get_rules_note().into()
    }

    /// Which desks are marked as having rules.
    fn ruled(&self) -> Vec<bool> {
        self.desks().iter().map(|desk| desk.ruled).collect()
    }

    fn fact(&self, label: &str) -> Option<String> {
        let facts = self.app.window().get_selection().facts;
        facts.iter().find(|fact| fact.label == label).map(|fact| fact.value.into())
    }

    /// Chooses a set in the open dialog and uses it.
    fn use_rules(&self, name: &str) {
        self.click(name);
        self.click(&format!("Use “{name}”"));
    }

    /// Opens the dialog in which this set is changed.
    fn change_rules(&self, name: &str) {
        if self.sheet() != SheetKind::Rules {
            self.with_control("r");
        }
        self.click(&format!("Change {name}…"));
        assert_eq!(self.sheet(), SheetKind::EditRules);
    }
}

#[test]
fn rules_apply_to_everyone_until_they_are_ended() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    teacher.click("Rules…");
    assert_eq!(
        (teacher.sheet(), window.get_rules_audience()),
        (SheetKind::Rules, "everyone (2)".into())
    );
    assert_eq!(teacher.set_names(), ["Exam", "No games", "Quiet", "One hour a day"]);
    let summary = window.get_rule_sets().row_data(0).unwrap().summary;
    assert_eq!(summary, "No internet · No USB drives, CDs, printing or Task Manager · Silent");
    assert!(!teacher.sees("End the rules"), "there is nothing to end yet");

    // The keyboard does it, too, and stays inside the list.
    [Key::DownArrow, Key::UpArrow, Key::UpArrow].iter().for_each(|key| teacher.main().key(*key));
    assert_eq!(teacher.chosen_set(), "Exam");
    teacher.main().key(Key::Return);
    assert_eq!(teacher.sheet(), SheetKind::None);
    teacher.until("it is told", || teacher.toast() == "“Exam” applies to everyone (2)");
    teacher.until("both follow them", || {
        students.iter().all(|one| one.is_offline() && one.rules().as_deref() == Some("Exam"))
    });
    assert!(students[0].pc.enforced().devices.block_printing);
    teacher.until("the board says so", || teacher.ruled() == [true, true]);
    assert_eq!(
        (window.get_rules_chip(), window.get_audience().rules),
        ("Exam".into(), "Exam".into())
    );

    teacher.with_control("r");
    assert_eq!(window.get_rules_now(), "“Exam” applies.");
    assert_eq!(window.get_rule_sets().row_data(0).unwrap().users, "2 PCs");
    teacher.click("End the rules");
    teacher.until("it is told", || teacher.toast() == "Ended the rules for everyone (2)");
    teacher.until("both are free", || {
        students.iter().all(|one| one.pc.enforced() == MachineRules::default())
    });
    teacher.until("the board says so", || teacher.ruled() == [false, false]);
    assert!(window.get_rules_chip().is_empty() && students[1].rules().is_none());
    assert!(students[1].has_heard(|deed| *deed == Deed::LiftedRules));

    let log = teacher.logged();
    assert!(log.contains(&"Set rules: Exam".into()), "{log:?}");
    assert!(log.iter().any(|action| action.starts_with("Ended the rules")), "{log:?}");
    teacher.close();
}

#[test]
fn the_teacher_hears_what_someone_tried() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    let apps = AppPolicy {
        mode: ListMode::BlockListed,
        patterns: vec![AppPattern::parse("starhopper.exe").unwrap()],
    };
    let set = RuleSet { name: "Only work".into(), apps, ..RuleSet::default() };
    teacher.handle().save_rules(set).unwrap();
    teacher.with_control("r");
    teacher.use_rules("Only work");
    // What was open before isn't something they tried.
    let is_warned = |deed: &Deed| matches!(deed, Deed::StoppingProgram { .. });
    teacher.until("they can save", || students.iter().all(|one| one.has_heard(is_warned)));
    assert_eq!(window.get_needs().row_count(), 0);

    students[1].pc.open_program("Star Hopper", "starhopper.exe");
    teacher.until("the teacher hears of it", || window.get_needs().row_count() == 1);
    let need = window.get_needs().row_data(0).unwrap();
    assert_eq!((need.kind, need.title.as_str()), (NeedKind::Blocked, "LAB-02"));
    assert!(need.note.starts_with("Tried Star Hopper at "), "{}", need.note);
    assert_eq!(teacher.desks()[1].note, "Tried Star Hopper");
    assert!(teacher.desks()[0].note.is_empty());

    // A click leads to the student.
    let label = format!("LAB-02. {}", need.note);
    teacher.click(&label);
    assert_eq!(teacher.chosen(), ["LAB-02"]);
    assert_eq!(teacher.fact("Rules").as_deref(), Some("Only work"));
    teacher.click("Choose nobody");
    teacher.with_control("r");
    teacher.click("End the rules");
    teacher.until("it is over", || window.get_needs().row_count() == 0);
    teacher.close();
}

#[test]
fn some_have_other_rules_for_a_while() {
    let (teacher, students) = Teacher::with_class(3);
    let window = teacher.app.window();
    teacher.with_control("r");
    teacher.use_rules("Quiet");
    teacher.until("everyone has them", || teacher.ruled() == [true; 3]);

    teacher.click("LAB-01");
    teacher.click("Rules…");
    assert_eq!(window.get_rules_audience(), "LAB-01");
    assert_eq!(teacher.chosen_set(), "Quiet", "what they have is where the list begins");
    teacher.click("Exam");
    teacher.pick("How long", 1);
    teacher.click("Use “Exam”");
    teacher.until("it is told until when", || {
        teacher.toast().starts_with("“Exam” applies to LAB-01 until ")
    });
    teacher.until("only one has them", || students[0].is_offline());
    assert!(students[1..].iter().all(|one| !one.is_offline()));
    teacher.until("it says what comes then", || {
        teacher.fact("Rules").is_some_and(|rules| {
            rules.starts_with("Exam until ") && rules.ends_with(", then Quiet")
        })
    });
    assert_eq!(window.get_rules_chip(), "Different rules");
    assert_eq!(window.get_audience().rules, "Exam");

    teacher.click("Rules…");
    assert!(window.get_rules_now().ends_with(", and then “Quiet” again."));
    teacher.click("End the rules");
    teacher.until("the usual ones are back", || {
        teacher.toast() == "“Quiet” applies to LAB-01 again"
            && students[0].rules().as_deref() == Some("Quiet")
    });
    teacher.until("everyone has the same", || window.get_rules_chip() == "Quiet");
    assert!(!students[0].is_offline());
    teacher.close();
}

#[test]
fn a_pc_that_is_away_hears_of_rules_when_it_is_back() {
    let (teacher, mut students) = Teacher::with_class(2);
    let window = teacher.app.window();
    let away = teacher.switch_off(students.pop().unwrap());
    teacher.until("one is gone", || window.get_audience().count == 1);
    teacher.with_control("r");
    teacher.use_rules("Exam");
    let toast = "“Exam” applies to LAB-01. The others get it when LAB-02 is back";
    teacher.until("it is told", || teacher.toast() == toast);
    teacher.click("LAB-02");
    assert_eq!(teacher.fact("Rules").as_deref(), Some("Exam, when the PC is back"));
    teacher.click("Choose nobody");

    let back = teacher.switch_on(away);
    teacher.until("it follows them", || back.is_offline());
    teacher.until("the board knows", || teacher.ruled() == [true, true]);
    assert_eq!(window.get_rules_chip(), "Exam");

    // The end of the rules waits in the same way.
    let away = teacher.switch_off(back);
    teacher.until("it is gone again", || window.get_audience().count == 1);
    teacher.click("LAB-02");
    teacher.with_control("r");
    teacher.click("End the rules");
    teacher.until("it is told", || teacher.toast() == "The rules end as soon as LAB-02 is back");
    assert_eq!(teacher.fact("Rules").as_deref(), Some("Exam, until the PC is back"));
    let back = teacher.switch_on(away);
    teacher.until("it is free", || {
        window.get_audience().count == 1 && window.get_audience().rules.is_empty()
    });
    assert_eq!(back.pc.enforced(), MachineRules::default());
    assert!(students[0].is_offline());
    teacher.close();
}

#[test]
fn new_rules_are_written_part_by_part() {
    let (teacher, _students) = Teacher::with_class(1);
    teacher.with_control("r");
    teacher.click("New rules…");
    assert_eq!(teacher.sheet(), SheetKind::EditRules);
    // The keyboard is where the name goes.
    teacher.main().type_text("Project week");

    teacher.click("All except these");
    teacher.fill(PROGRAMS, "starhopper.exe\nC:\\Games");

    teacher.click("Websites");
    teacher.click("Only these");
    teacher.fill(WEBSITES, "atlas.example\nrivers.example/photos");
    teacher.fill("Also blocked: words in the title", "game\nquiz\nGame");
    teacher.pick("A blocked page", 2);
    teacher.fill("The page that opens instead", "atlas.example/start");

    teacher.click("The PC");
    ["USB drives", "Printing", "Sign out", "Change a password"]
        .iter()
        .for_each(|what| teacher.click(what));
    teacher.click("No louder than");
    // Its middle.
    teacher.click("The loudest it may be, in percent");

    teacher.click("Time limit");
    teacher.click("Limit how long each student can use the PC in a day");
    teacher.fill("Minutes a day", "90");
    teacher.pick("When the time is up", 0);
    teacher.fill("What they read five minutes before", "");
    teacher.click("It counts for administrators too");

    teacher.click("When");
    teacher.click("At certain times of the week");
    teacher.click("Friday, time 1");
    teacher.click("Saturday, time 1");
    teacher.fill("To, time 1", "12:15");
    teacher.click("Another time");
    teacher.click("Another time");
    for day in ["Monday", "Tuesday", "Wednesday", "Thursday"] {
        teacher.click(&format!("{day}, time 2"));
    }
    teacher.fill("From, time 2", "9");
    teacher.fill("To, time 2", "10.30");
    teacher.click("Take time 3 out");
    teacher.click("Save");
    assert_eq!((teacher.sheet(), teacher.problem()), (SheetKind::Rules, String::new()));
    assert_eq!(teacher.chosen_set(), "Project week", "ready to be used");

    let days = |days: &[Weekday]| days.iter().copied().collect::<DaySet>();
    let time = |days, start: &str, end: &str| WeeklyWindow {
        days,
        start: start.parse().unwrap(),
        end: end.parse().unwrap(),
    };
    let most = [Weekday::Monday, Weekday::Tuesday, Weekday::Wednesday, Weekday::Thursday];
    let first = days(&[&most[..], &[Weekday::Saturday]].concat());
    let expected = RuleSet {
        id: teacher.set("Project week").unwrap().id,
        name: "Project week".into(),
        block_internet: false,
        apps: AppPolicy {
            mode: ListMode::BlockListed,
            patterns: ["starhopper.exe", "C:\\Games"]
                .map(|text| AppPattern::parse(text).unwrap())
                .into(),
        },
        sites: SitePolicy {
            mode: ListMode::OnlyListed,
            patterns: ["atlas.example", "rivers.example/photos"]
                .map(|text| SitePattern::parse(text).unwrap())
                .into(),
            keywords: vec!["game".into(), "quiz".into()],
            on_block: OnBlock::Redirect("atlas.example/start".into()),
        },
        devices: DeviceRules {
            block_usb_storage: true,
            block_printing: true,
            ..DeviceRules::default()
        },
        screen: ScreenRules {
            no_sign_out: true,
            no_password_change: true,
            ..ScreenRules::default()
        },
        sound: Some(SoundRule { muted: false, volume_percent: Percent::new(50).ok() }),
        limit: Some(DailyLimit {
            minutes: 90,
            countdown_secs: 60,
            warning: None,
            action: LimitAction::SignOut,
            include_admins: true,
        }),
        schedule: Some(WeeklySchedule {
            windows: vec![
                time(first, "08:00", "12:15"),
                time(days(&[Weekday::Friday]), "09:00", "10:30"),
            ],
        }),
    };
    assert_eq!(teacher.set("Project week"), Some(expected.clone()));

    // Opened again, everything is where it was, and saving it changes nothing.
    teacher.change_rules("Project week");
    let form = teacher.app.window().get_rules_form();
    assert_eq!(form.apps, "starhopper.exe\nC:\\Games");
    assert!(form.no_usb && !form.no_discs && form.limited && form.timed);
    teacher.click("When");
    assert!(teacher.sees("From, time 2") && !teacher.sees("From, time 3"));
    teacher.click("Save");
    assert_eq!(teacher.sheet(), SheetKind::Rules);
    assert_eq!(teacher.set("Project week"), Some(expected));
    teacher.close();
}

#[test]
fn what_is_wrong_is_shown_where_it_is() {
    let (teacher, _students) = Teacher::with_class(1);
    teacher.with_control("r");
    teacher.click("New rules…");
    teacher.click("Save");
    assert_eq!(teacher.problem_at(), (0, "Give these rules a name first.".into()));
    teacher.fill("Name of these rules", " exam ");
    teacher.click("Save");
    assert_eq!(teacher.problem_at(), (0, "There are rules called “Exam” already.".into()));
    teacher.fill("Name of these rules", "Tests");

    teacher.click("Websites");
    teacher.click("Only these");
    teacher.click("When");
    teacher.click("Save");
    let empty = "Websites: the list is empty. Choose “None” then.";
    assert_eq!(teacher.problem_at(), (1, empty.into()));
    teacher.fill(WEBSITES, "atlas.example\nnot a website");
    teacher.click("Programs");
    teacher.click("Save");
    let (tab, problem) = teacher.problem_at();
    assert!(tab == 1 && problem.starts_with("Websites, line 2: "), "{tab}: {problem}");
    // A list that isn't used doesn't have to be right.
    teacher.click("No internet at all");

    teacher.click("Time limit");
    teacher.click("Limit how long each student can use the PC in a day");
    teacher.fill("Minutes a day", "an hour");
    teacher.click("Programs");
    teacher.click("Save");
    let minutes = "Type how many minutes a day, from 0 to 1440.";
    assert_eq!(teacher.problem_at(), (3, minutes.into()));
    teacher.fill("Minutes a day", "60");

    teacher.click("When");
    teacher.click("At certain times of the week");
    for day in ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday"] {
        teacher.click(&format!("{day}, time 1"));
    }
    teacher.click("Programs");
    teacher.click("Save");
    assert_eq!(teacher.problem_at(), (4, "Choose at least one day.".into()));
    teacher.click("Sunday, time 1");
    teacher.fill("To, time 1", "late");
    teacher.click("Save");
    let time = "Type when it starts and ends, such as 08:30.";
    assert_eq!(teacher.problem_at(), (4, time.into()));
    teacher.fill("To, time 1", "18:00");
    // Enter in the name saves as well.
    teacher.click("Name of these rules");
    teacher.main().key(Key::Return);
    assert_eq!((teacher.sheet(), teacher.problem()), (SheetKind::Rules, String::new()));
    assert!(teacher.set("Tests").is_some_and(|set| set.block_internet));
    teacher.close();
}

#[test]
fn changes_reach_the_pcs_that_have_the_rules() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    teacher.with_control("r");
    teacher.use_rules("Quiet");
    teacher.until("everyone has them", || teacher.ruled() == [true, true]);
    teacher.change_rules("Quiet");
    let told = "2 PCs have these rules and get the change at once.";
    assert_eq!(window.get_rules_users(), told);
    teacher.main().type_text(" and safe");
    teacher.click("The PC");
    teacher.click("USB drives");
    teacher.click("Save");
    assert_eq!(teacher.set_names()[2], "Quiet and safe");
    let has_changed = |one: &Student| {
        one.pc.enforced().devices.block_usb_storage
            && one.rules().as_deref() == Some("Quiet and safe")
    };
    teacher.until("the change is there", || students.iter().all(has_changed));
    teacher.until("the board knows", || window.get_rules_chip() == "Quiet and safe");

    // Whoever has rules that are deleted keeps them until they are ended.
    teacher.change_rules("Quiet and safe");
    teacher.click("Delete…");
    assert_eq!(teacher.sheet(), SheetKind::EditRules, "it only asks at first");
    assert!(teacher.sees("PCs that have them keep them until you end them there."));
    teacher.click("Yes, delete them");
    assert_eq!(teacher.set_names(), ["Exam", "No games", "One hour a day"]);
    assert!(students.iter().all(has_changed));
    teacher.click("End the rules");
    teacher.until("both are free", || {
        students.iter().all(|one| one.pc.enforced() == MachineRules::default())
    });
    teacher.close();
}

#[test]
fn lists_come_from_what_is_open_and_from_files() {
    let (teacher, _students) = Teacher::with_class(2);
    let window = teacher.app.window();
    teacher.with_control("r");
    teacher.click("New rules…");
    teacher.main().type_text("Tests");
    teacher.click("All except these");
    teacher.click("Save to a file…");
    assert_eq!(teacher.problem(), "There is nothing in the list to save.");
    teacher.click("Choose from what is open…");
    teacher.until("they have answered", || window.get_rules_open_now().row_count() > 0);
    let open: Vec<String> = window.get_rules_open_now().iter().map(String::from).collect();
    assert_eq!(open, ["Star Hopper (starhopper.exe)", "Writer (writer.exe)"]);
    teacher.pick("Add one that is open", 0);
    // Once is enough.
    teacher.pick("Add one that is open", 0);
    assert_eq!(window.get_rules_form().apps.trim_end(), "starhopper.exe");

    let file = teacher.folder.path().join("Games.txt");
    fs::write(&file, "# Games\r\nchess*.exe\r\nstarhopper.exe\r\ngo:fish.exe\r\n").unwrap();
    teacher.picks.borrow_mut().push(file.clone());
    teacher.click("Add from a file…");
    assert_eq!(*teacher.asked_for.borrow(), [Wanted::List]);
    teacher.until("it is read", || window.get_rules_form().apps.contains("chess*.exe"));
    assert_eq!(window.get_rules_form().apps.trim_end(), "starhopper.exe\nchess*.exe");
    assert!(
        teacher
            .problem()
            .starts_with("Added 1 program from Games.txt. One line couldn't be read: ")
    );

    // What was saved can be read again, also by other programs.
    let saved = teacher.folder.path().join("Tests - programs.txt");
    *teacher.save_as.borrow_mut() = Some(saved.clone());
    teacher.click("Save to a file…");
    teacher.until("it is saved", || teacher.list_note().starts_with("Saved the list as "));
    assert_eq!(fs::read_to_string(&saved).unwrap(), "starhopper.exe\r\nchess*.exe\r\n");

    teacher.click("Websites");
    teacher.click("Only these");
    fs::write(&file, "https://atlas.example/\nrivers.example\n").unwrap();
    teacher.click("Add from a file…");
    teacher.until("it is read", || teacher.list_note() == "Added 2 websites from Games.txt.");
    assert_eq!(window.get_rules_form().sites.trim_end(), "atlas.example\nrivers.example");
    assert!(teacher.problem().is_empty());
    teacher.picks.borrow_mut()[0] = teacher.folder.path().join("gone.txt");
    teacher.click("Add from a file…");
    teacher.until("it is told", || teacher.problem().starts_with("gone.txt can't be read: "));
    teacher.close();
}

#[test]
fn unsaved_changes_arent_lost_by_accident() {
    let (teacher, _students) = Teacher::with_class(1);
    let before = teacher.set("Exam").unwrap();
    // Nothing has changed, so there is nothing to ask.
    teacher.change_rules("Exam");
    teacher.click("Cancel");
    assert_eq!(teacher.sheet(), SheetKind::Rules);

    teacher.change_rules("Exam");
    teacher.main().type_text(" 2");
    let asked = "Your changes aren't saved. Cancel once more to drop them.";
    teacher.main().key(Key::Escape);
    teacher.breathe();
    assert_eq!((teacher.sheet(), teacher.problem()), (SheetKind::EditRules, asked.into()));
    // Going on counts as a new change.
    teacher.click("The PC");
    teacher.click("Lock");
    teacher.click("Cancel");
    assert_eq!(teacher.sheet(), SheetKind::EditRules);
    teacher.click("Cancel");
    assert_eq!((teacher.sheet(), teacher.problem()), (SheetKind::Rules, String::new()));
    assert_eq!(teacher.set("Exam"), Some(before));
    teacher.close();
}

#[test]
fn a_password_for_more_time_is_set_and_forgotten() {
    let (teacher, _students) = Teacher::with_class(1);
    let password = || teacher.handle().settings().rules.password;
    teacher.change_rules("One hour a day");
    teacher.click("Time limit");
    teacher.fill(PASSWORD, "abc");
    teacher.click("Programs");
    teacher.click("Save");
    teacher.until("it is too short", || !teacher.problem().is_empty());
    let short = "That password can't be used: use at least 4 characters.";
    assert_eq!(teacher.problem_at(), (3, short.into()));
    assert!(password().is_none());
    teacher.fill(PASSWORD, "Plum tree 7");
    teacher.click("Save");
    teacher.until("it is saved", || teacher.sheet() == SheetKind::Rules);
    assert!(password().is_some_and(|password| password.is("Plum tree 7")));

    // It stays until somebody wants to be without one.
    teacher.change_rules("Exam");
    teacher.click("Save");
    assert!(password().is_some());
    teacher.change_rules("One hour a day");
    teacher.click("Time limit");
    teacher.click("Forget it");
    assert!(!teacher.sees("Forget it") && password().is_some());
    teacher.click("Save");
    teacher.until("it is gone", || password().is_none());
    teacher.close();
}

#[test]
fn rules_pause_and_time_is_given() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    teacher.click("LAB-01");
    teacher.with_control("r");
    teacher.use_rules("One hour a day");
    teacher.until("the time is known", || window.get_audience().limited == 1);
    assert_eq!(teacher.fact("Time left").as_deref(), Some("1 hour"));
    teacher.click("Choose nobody");
    assert_eq!(window.get_rules_chip(), "One hour a day on 1 of 2");

    // Only whoever has a limit gets more, even if everyone could.
    teacher.click("Give more time…");
    assert_eq!(
        (teacher.sheet(), window.get_rules_audience()),
        (SheetKind::MoreTime, "LAB-01".into())
    );
    assert_eq!(window.get_time_left(), "1 hour left for today.");
    teacher.click("30");
    teacher.click("Give 30 minutes");
    teacher.until("it is told", || teacher.toast() == "Gave LAB-01 30 more minutes");
    assert!(students[0].has_heard(|deed| *deed == Deed::GaveTime(30)));
    teacher.click("LAB-01");
    teacher.until("it has arrived", || {
        teacher.fact("Time left").as_deref() == Some("1 hour 30 minutes")
    });

    teacher.click("Pause rules");
    teacher.until("it is told", || teacher.toast() == "Paused the rules for LAB-01");
    teacher.until("they rest", || window.get_audience().rules_paused);
    assert_eq!(teacher.fact("Rules").as_deref(), Some("One hour a day, paused"));
    assert_eq!((teacher.ruled(), students[0].rules()), (vec![false, false], None));
    teacher.click("Resume rules");
    teacher.until("it is told", || teacher.toast() == "The rules apply to LAB-01 again");
    teacher.until("they apply", || teacher.ruled() == [true, false]);
    let log = teacher.logged();
    for action in ["Paused the rules", "Let the rules apply again", "Gave more time"] {
        assert!(log.iter().any(|logged| logged.starts_with(action)), "{action}: {log:?}");
    }
    teacher.close();
}

#[test]
fn whoever_may_only_look_cant_give_rules() {
    let (teacher, students) = Teacher::with_class_as(Role::Viewer, 1);
    teacher.with_control("r");
    teacher.use_rules("Exam");
    let refused = "It didn't work for LAB-01: this needs the Teacher role";
    teacher.until("the reason is told", || teacher.toast() == refused);
    assert_eq!(students[0].pc.enforced(), MachineRules::default());
    assert_eq!(teacher.ruled(), [false]);
    teacher.close();
}
