//! Hardware that goes missing: the alarm, the desk, the list, and what is saved of it.

use std::{fs, time::Duration};

use roomwright_console::ui::{DeskState, NeedKind, PartDeed, SheetKind};
use rw_console::{ConsoleSettings, KnownPc};
use rw_proto::{
    Command, EquipmentCommand, EquipmentState, LastUser, ListedPart, Loss, Part, PartKind,
    PublicKey, Standing,
};
use rw_store::{EquipmentBook, KnownEquipment, SettingsFile};
use slint::Model;
use tempfile::TempDir;

use crate::teacher::{Student, Teacher};

fn in_slot_b(part: &Part) -> bool {
    part.place.as_deref() == Some("DIMM B1")
}

fn is_mouse(part: &Part) -> bool {
    part.kind == PartKind::Mouse
}

impl Teacher {
    fn lists_are_here(&self, students: &[Student]) {
        self.until("every PC has told what it has", || {
            let known = |student: &Student| self.handle().equipment(&student.key());
            students.iter().all(|it| known(it).is_some_and(|known| known.state.since.is_some()))
        });
    }

    /// The PC looks twice, some time apart, so it is sure.
    fn look_twice(&self, student: &Student) {
        for _ in 0..2 {
            self.handle().send(&student.key(), &Command::Equipment(EquipmentCommand::Look));
            for _ in 0..5 {
                self.breathe();
            }
            student.pc.let_pass(Duration::from_secs(60));
        }
    }

    fn equipment(&self) -> Vec<(String, String, String)> {
        let rows = self.app.window().get_equipment();
        rows.iter().map(|it| (it.pc.into(), it.name.into(), it.state.into())).collect()
    }
}

#[test]
fn stolen_memory_sounds_the_alarm_and_leaves_a_record() {
    let (teacher, mut students) = Teacher::with_class(2);
    let window = teacher.app.window();
    teacher.lists_are_here(&students);
    assert_eq!((window.get_alarm().as_str(), teacher.alarms.get()), ("", 0));

    let off = teacher.switch_off(students.remove(0));
    teacher.until("it is off", || teacher.desks()[0].state == DeskState::Offline);
    let student = teacher.switch_on_without(off, in_slot_b);
    teacher.until("the alarm", || window.get_alarm() != "");
    let alarm = window.get_alarm().to_string();
    assert!(alarm.starts_with("8 GB of memory is missing from LAB-01: last there "), "{alarm}");
    assert!(alarm.ends_with("student1 was signed in."), "{alarm}");
    assert!(teacher.sees(&alarm));
    assert_eq!(teacher.alarms.get(), 1);
    // The desk says it as well, for as long as it is true.
    let desk = teacher.desks()[0].clone();
    assert_eq!(desk.gone, "Memory missing");
    let need = window.get_needs().row_data(0).unwrap();
    assert_eq!((need.title.as_str(), need.kind), ("LAB-01", NeedKind::Gone));
    assert_eq!(need.note, "Missing: 8 GB of memory");
    teacher.click("LAB-01");
    assert_eq!(teacher.fact("Missing").as_deref(), Some("8 GB of memory"));

    teacher.click("Show equipment");
    assert_eq!((teacher.sheet(), window.get_alarm().as_str()), (SheetKind::Equipment, ""));
    let memory = ("LAB-01".into(), "Halden DDR4-3200".into(), "Missing".into());
    assert_eq!(teacher.equipment(), [memory]);
    assert!(window.get_equipment_words().starts_with("1 part is missing. "));
    let row = window.get_equipment().row_data(0).unwrap();
    let serial = row.serial.to_string();
    assert!(!serial.is_empty() && row.note.contains("student1 was signed in"), "{row:?}");

    // Somebody finds a module and wants to know where it belongs.
    teacher.click("Everything");
    assert!(teacher.equipment().len() > 10);
    teacher.fill("Find a part", &serial.to_lowercase());
    assert_eq!(teacher.equipment().len(), 1);
    teacher.fill("Find a part", "no such thing");
    assert!(teacher.equipment().is_empty() && teacher.sees("Nothing matches."));
    teacher.fill("Find a part", "");

    // The caretaker had taken it, so the list follows once the teacher has said yes.
    let question = "Take 1 missing part off the list of LAB-01?";
    assert_eq!(window.get_equipment_question(), question);
    teacher.click("All right as it is…");
    assert!(teacher.sees(question));
    assert_eq!(teacher.desks()[0].gone, "Memory missing");
    teacher.click("Yes, it's all right");
    teacher.until("the list has changed", || teacher.desks()[0].gone.is_empty());
    teacher.until("it says so", || teacher.toast() == "The list is up to date");
    assert!(window.get_equipment_question().is_empty());
    teacher.click("What happened");
    let happened: Vec<_> = teacher.equipment().into_iter().map(|(_, _, state)| state).collect();
    assert_eq!(happened, ["Taken off the list", "Went missing"]);
    assert!(window.get_equipment().row_data(0).unwrap().note.ends_with(", by Ms Okonkwo"));
    teacher.click("Close");
    drop(student);
    teacher.close();
}

#[test]
fn a_mouse_that_is_back_needs_no_alarm() {
    let (teacher, students) = Teacher::with_class(1);
    let window = teacher.app.window();
    teacher.lists_are_here(&students);
    let student = &students[0];
    student.pc.let_pass(Duration::from_secs(60 * 60));
    let mouse = student.pc.take_away(is_mouse).remove(0);
    teacher.look_twice(student);
    teacher.until("the alarm", || window.get_alarm().starts_with("A mouse is missing from LAB-01"));
    assert_eq!(teacher.desks()[0].gone, "Mouse missing");
    student.pc.plug_in(mouse.clone());
    teacher.look_twice(student);
    teacher.until("all is well", || window.get_alarm().is_empty());
    assert!(teacher.desks()[0].gone.is_empty());

    // With the sound switched off there's still something to see.
    teacher.with_control("i");
    assert_eq!(teacher.sheet(), SheetKind::Equipment);
    assert!(window.get_equipment_sound());
    teacher.click("Sound the alarm on this PC too");
    assert!(!teacher.handle().settings().view.alarm_sound);
    student.pc.take_away(is_mouse);
    let other = Part { id: "usb:Tapwell M20".into(), name: "Tapwell M20".into(), ..mouse };
    student.pc.plug_in(other);
    teacher.look_twice(student);
    teacher.until("the list says so", || window.get_equipment().row_count() == 1);
    assert_eq!(teacher.alarms.get(), 1);
    assert!(!window.get_alarm().is_empty());

    // The new one takes the place of the old one, one after the other.
    teacher.click("Take off list");
    teacher.until("it's off", || teacher.toast() == "Tapwell M10 is off the list of LAB-01");
    teacher.click("Everything");
    teacher.fill("Find a part", "M20");
    let row = || window.get_equipment().row_data(0).unwrap();
    teacher.until("the new one is there", || window.get_equipment().row_count() == 1);
    assert_eq!((row().state.as_str(), row().deed), ("New here", PartDeed::Add));
    teacher.click("Add to list");
    teacher.until("it belongs to the PC", || row().state == "There");

    // Everything goes into a table, for the school's records.
    let file = teacher.folder.path().join("Equipment.csv");
    *teacher.save_as.borrow_mut() = Some(file.clone());
    teacher.click("Save as a table…");
    teacher.until("it is saved", || teacher.toast().starts_with("Saved "));
    let text = fs::read_to_string(&file).unwrap();
    let title =
        "PC,Name,Kind,Part,Serial number,Size,Place,State,Last there,Noticed,Last signed in";
    assert!(text.trim_start_matches('\u{feff}').starts_with(title), "{text}");
    assert!(text.contains("LAB-01,LAB-01,Mouse,Tapwell M20,"), "{text}");
    teacher.close();
}

#[test]
fn a_stolen_part_gives_itself_away_in_another_pc() {
    let (teacher, students) = Teacher::with_class(2);
    let window = teacher.app.window();
    teacher.lists_are_here(&students);
    let [robbed, other] = students.as_slice() else { unreachable!() };
    robbed.pc.let_pass(Duration::from_secs(60 * 60));
    let is_drive = |part: &Part| part.kind == PartKind::Drive;
    let drive = robbed.pc.take_away(is_drive).remove(0);
    teacher.look_twice(robbed);
    teacher.until("the alarm", || window.get_alarm().starts_with("A 512 GB drive is missing"));
    // Closing the alarm doesn't make anyone forget the drive.
    teacher.click("Close the alarm");
    assert!(window.get_alarm().is_empty());
    other.pc.plug_in(Part { id: "drive:second".into(), ..drive });
    teacher.look_twice(other);
    let found = "The 512 GB drive missing from LAB-01 is in LAB-02 now.";
    teacher.until("it is found", || window.get_alarm() == found);
    assert_eq!(teacher.alarms.get(), 2);
    teacher.click("Show equipment");
    assert_eq!(teacher.equipment()[0].2, "Now in LAB-02");
    teacher.click("Everything");
    teacher.fill("Find a part", "missing from LAB-01");
    assert_eq!(teacher.equipment().len(), 1);
    // It's told once, not every time that somebody looks.
    teacher.look_twice(other);
    assert!(window.get_alarm().is_empty());
    teacher.close();
}

#[test]
fn what_was_missing_yesterday_is_on_the_desk_but_no_alarm() {
    let folder = TempDir::new().unwrap();
    let pc = PublicKey([7; 32]);
    let known_pc = KnownPc {
        key: pc,
        name: "LAB-07".into(),
        nickname: None,
        address: None,
        cards: Vec::new(),
        group: Vec::new(),
        place: None,
        server: None,
    };
    SettingsFile::new(folder.path().join("console.toml"))
        .save(&ConsoleSettings { pcs: vec![known_pc], ..ConsoleSettings::default() })
        .unwrap();
    let part = |place: &str| Part {
        kind: PartKind::Memory,
        id: format!("memory:{place}"),
        name: "Halden DDR4-3200".into(),
        serial: Some(format!("H8-{place}")),
        place: Some(place.into()),
        size: Some(8 << 30),
    };
    let last_user = Some(LastUser { name: "uma.berg".into(), until: 1_000 });
    let loss = Loss { last_seen: 1_000, noticed: 2_000, last_user };
    let parts = ["A1", "B1"]
        .map(|place| ListedPart { part: part(place), standing: Standing::Missing(loss.clone()) });
    let state =
        EquipmentState { since: Some(0), parts: parts.to_vec(), ..EquipmentState::default() };
    let (book, _) = EquipmentBook::open(folder.path().join("equipment.redb")).unwrap();
    book.write(pc, Some(KnownEquipment { heard: 2_000, state }));
    drop(book);

    let teacher = Teacher::open_in(folder, false);
    teacher.breathe();
    assert_eq!(teacher.desks()[0].gone, "2 parts missing");
    assert_eq!((teacher.app.window().get_alarm().as_str(), teacher.alarms.get()), ("", 0));
    // It can be looked up while the PC is off, but only a PC that is on can change its list.
    teacher.with_control("i");
    assert_eq!(teacher.equipment().len(), 2);
    assert!(!teacher.app.window().get_equipment().row_data(0).unwrap().ready);
    assert!(teacher.app.window().get_equipment_question().is_empty());
    teacher.close();
}
