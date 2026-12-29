//! Names and groups from a list, and back into one.

use std::fs;

use roomwright_console::{files::Wanted, ui::SheetKind};

use crate::teacher::Teacher;

#[test]
fn a_list_shows_what_it_would_change_and_then_does_it() {
    let (teacher, _students) = Teacher::with_class(3);
    let window = teacher.app.window();
    let folder = tempfile::TempDir::new().unwrap();
    let file = folder.path().join("Year 8.csv");
    // The way Excel writes it in many countries.
    fs::write(&file, b"PC;Name;Group\r\nLAB-01;Zo\xEB Lind;Year 8 / Set 2\r\nLAB-07;Ben;\r\n")
        .unwrap();
    *teacher.picks.borrow_mut() = vec![file.clone()];
    window.invoke_ask_for_names();
    teacher.until("the list is on show", || teacher.sheet() == SheetKind::Names);
    assert_eq!(teacher.asked_for.borrow().last(), Some(&Wanted::Names));
    for text in ["Year 8.csv", "1 PC changes.", "LAB-07 isn't one of your PCs."] {
        assert!(teacher.sees(text), "{text}");
    }
    assert!(teacher.sees("Zoë Lind") && teacher.sees("was LAB-01") && teacher.sees("was no group"));
    // Nothing has happened so far.
    assert_eq!(teacher.names(), ["LAB-01", "LAB-02", "LAB-03"]);
    teacher.click("Use this list");
    assert_eq!((teacher.sheet(), teacher.toast().as_str()), (SheetKind::None, "1 PC changed"));
    // Everybody keeps their seat.
    assert_eq!(teacher.names(), ["Zoë Lind", "LAB-02", "LAB-03"]);
    let settings = teacher.handle().settings();
    assert_eq!(settings.pcs[0].nickname.as_deref(), Some("Zoë Lind"));
    assert_eq!(settings.pcs[0].group, ["Year 8", "Set 2"]);

    // Saved and read again, the same list changes nothing.
    let saved = folder.path().join("Names and groups.csv");
    *teacher.save_as.borrow_mut() = Some(saved.clone());
    window.invoke_save_names();
    teacher.until("it is saved", || teacher.toast().starts_with("Saved "));
    let text = fs::read_to_string(&saved).unwrap();
    assert!(text.contains("LAB-01,Zoë Lind,Year 8 / Set 2\r\nLAB-02,LAB-02,\r\n"), "{text}");
    *teacher.picks.borrow_mut() = vec![saved];
    window.invoke_ask_for_names();
    let same = "Your PCs have these names and groups already.";
    teacher.until("the list is on show", || teacher.sees(same));
    assert!(!teacher.sees("Use this list"));

    // Another file that is no such list says what is missing.
    fs::write(&file, "Phone\r\n123\r\n").unwrap();
    *teacher.picks.borrow_mut() = vec![file];
    teacher.click("Another list…");
    teacher.until("it says why", || window.get_problem().contains("a column called “PC”"));
    assert!(!teacher.sees(same));
    teacher.click("Close");
    assert_eq!(teacher.sheet(), SheetKind::None);
    teacher.close();
}
