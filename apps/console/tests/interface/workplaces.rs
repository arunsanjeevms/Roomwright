//! Desks of students who work on a server over Remote Desktop.

use roomwright_console::ui::SheetKind;
use rw_proto::PowerAction;
use slint::{Model, platform::Key};

use crate::teacher::{Student, Teacher};

/// LAB-01 is a server, and the others work on it.
fn server_with(size: u32) -> (Teacher, Vec<Student>) {
    let (teacher, students) = Teacher::with_class(size + 1);
    let server = students[0].key();
    let change = |settings: &mut rw_console::ConsoleSettings| {
        for pc in settings.pcs.iter_mut().filter(|pc| pc.key != server) {
            pc.server = Some(server);
        }
    };
    teacher.handle().change_settings(change).unwrap();
    (teacher, students)
}

#[test]
fn only_the_server_itself_can_be_switched_off() {
    let (teacher, students) = server_with(2);
    let power = |action: &str| {
        teacher.click("Power…");
        teacher.click(action);
        teacher.pick("How long students see a countdown first", 0);
        teacher.click(action);
    };
    teacher.click("LAB-02");
    power("Restart");
    teacher.until("the teacher knows", || teacher.toast().starts_with("Others may be working"));
    // Signing out is everybody's own matter.
    power("Sign out");
    let went = || students[1].pc.went() == [(PowerAction::SignOut, false)];
    teacher.until("the student is signed out", went);

    // For the whole class, that means the server.
    teacher.main().key(Key::Escape);
    power("Restart");
    teacher
        .until("the server restarts", || students[0].pc.went() == [(PowerAction::Restart, false)]);
    teacher.until("the teacher knows", || teacher.toast() == "Restarting LAB-01");
    assert!(students[2].pc.went().is_empty());
    teacher.close();
}

#[test]
fn a_server_goes_with_everybody_on_it() {
    let (teacher, students) = server_with(2);
    let window = teacher.app.window();
    teacher.click("LAB-03");
    teacher.main().key(Key::Delete);
    assert_eq!(teacher.sheet(), SheetKind::Remove);
    assert!(window.get_remove_note().contains("signs in to the server again"));
    teacher.click("Remove");
    teacher.until("the desk is gone", || teacher.names() == ["LAB-01", "LAB-02"]);

    teacher.click("LAB-01");
    teacher.main().key(Key::Delete);
    assert!(window.get_remove_note().contains("goes with it"));
    teacher.click("Remove");
    teacher.until("nobody is left", || teacher.names().is_empty());
    let settings = teacher.handle().settings();
    assert!(settings.pcs.is_empty());
    assert_eq!(settings.removed, [students[0].key()]);
    teacher.close();
}

#[test]
fn the_hardware_is_the_servers() {
    let (teacher, _students) = server_with(1);
    teacher.click("LAB-02");
    let window = teacher.app.window();
    teacher.main().holding(Key::Control, |actor| actor.key("i"));
    assert_eq!(teacher.sheet(), SheetKind::Equipment);
    window.set_equipment_page(1);
    window.invoke_refresh_equipment();
    teacher.until("its parts are listed", || window.get_equipment().row_count() > 0);
    assert!(window.get_equipment().iter().all(|row| row.pc == "LAB-01"));
    teacher.close();
}
