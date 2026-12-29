//! The report about what PCs are and have, and what is saved of it.

use std::fs;

use roomwright_console::ui::{DeskState, SheetKind, SystemRow};
use rw_proto::Role;
use rw_student::Deed;
use slint::Model;

use crate::teacher::Teacher;

impl Teacher {
    fn report(&self) -> Vec<String> {
        self.app.window().get_system_rows().iter().map(|row| row.label.into()).collect()
    }

    fn report_row(&self, start: &str) -> SystemRow {
        let rows = self.app.window().get_system_rows();
        let row = rows.iter().find(|row| row.label.starts_with(start));
        row.unwrap_or_else(|| panic!("no {start} in {:#?}", self.report()))
    }

    fn everybody_has_answered(&self, words: &str) {
        self.until("the answers", || self.app.window().get_system_words() == words);
    }
}

#[test]
fn a_teacher_sees_what_all_pcs_have() {
    let (teacher, mut students) = Teacher::with_class(4);
    let window = teacher.app.window();
    teacher.with_control_and_shift("i");
    assert_eq!(teacher.sheet(), SheetKind::System);
    teacher.everybody_has_answered("4 of 4 PCs have answered");
    // Side by side, and the full drive stands out.
    let rows = teacher.report();
    assert_eq!(rows.len(), 4);
    assert!(rows[0].starts_with("LAB-01, PC1, Fenwick Study 40, Northgate"), "{}", rows[0]);
    for student in &students {
        let deed = Deed::LookedUpPc { and_people: false };
        teacher.until("they are told", || student.pc.news().iter().any(|news| news.deed == deed));
    }

    // Only the fourth of them has the game.
    teacher.click("Programs");
    let game = teacher.report_row("Star Hopper");
    assert_eq!(game.label, "Star Hopper, Comet Yard, 1.9.2, 1 PC, Only LAB-04");
    assert!(teacher.report_row("Writer").label.ends_with("All 4 PCs"));
    teacher.fill("Find something in the report", "comet");
    assert_eq!(teacher.report().len(), 1);
    teacher.fill("Find something in the report", "no such thing");
    assert!(teacher.report().is_empty() && teacher.sees("Nothing matches."));
    teacher.fill("Find something in the report", "");

    teacher.pick("Whose report", 4);
    assert!(window.get_system_words().starts_with("LAB-04, as of "));
    assert!(teacher.report_row("Star Hopper").label.ends_with("2 Dec 2026, Only for one user"));
    teacher.click("Overview");
    assert_eq!(teacher.report_row("Memory").label.split(',').nth(1), Some(" 16 GB"));
    teacher.click("Network");
    assert!(teacher.report().contains(&"Ethernet, connected".to_owned()));
    // Who uses a PC is only for administrators.
    assert!(!teacher.report().iter().any(|line| line.contains("Library")));
    teacher.click("Accounts");
    assert!(teacher.sees("Only a console with the Admin role is told who uses a PC."));
    teacher.click("Close");

    // It can also be about one PC only, and one that is off says why there is nothing.
    let off = teacher.switch_off(students.remove(1));
    teacher.until("it is off", || teacher.desks()[1].state == DeskState::Offline);
    teacher.click("LAB-03");
    teacher.click("PC report…");
    teacher.until("the answer", || window.get_system_words().starts_with("LAB-03, as of "));
    assert_eq!(window.get_system_pcs().row_count(), 1);
    assert!(!teacher.sees("Whose report"));
    teacher.click("Close");
    drop(off);
    teacher.close();
}

#[test]
fn an_administrator_saves_everything_as_a_workbook() {
    let (teacher, _students) = Teacher::with_class_as(Role::Admin, 2);
    let window = teacher.app.window();
    teacher.with_control_and_shift("i");
    teacher.everybody_has_answered("2 of 2 PCs have answered");
    teacher.click("Accounts");
    assert_eq!(teacher.report_row("LAB-02, student2").label.split(", ").nth(2), Some("Standard"));
    teacher.pick("Whose report", 1);
    teacher.click("Network");
    // The PC beside it is known by its network card.
    assert!(teacher.report_row("10.0.4.22").label.starts_with("10.0.4.22, LAB-02 ("));
    assert!(teacher.report_row("Library guests").label.ends_with("21 Oct 2026"));
    teacher.pick("Whose report", 0);

    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("PCs.xlsx");
    *teacher.save_as.borrow_mut() = Some(file.clone());
    teacher.click("Save as a workbook…");
    teacher.until("it is saved", || teacher.toast() == format!("Saved {}", file.display()));
    assert!(fs::read(&file).unwrap().starts_with(b"PK"));

    let before = window.get_system_words();
    teacher.click("Ask again");
    teacher.until("they have answered again", || !window.get_system_waiting());
    assert_eq!(window.get_system_words(), before);
    teacher.click("Close");
    teacher.close();
}
