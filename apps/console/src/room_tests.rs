use rw_proto::MonitorInfo;

use super::*;

fn key(id: u8) -> PublicKey {
    PublicKey([id; 32])
}

fn pc(id: u8, name: &str, group: &[&str], place: Option<(f32, f32)>) -> KnownPc {
    KnownPc {
        key: key(id),
        name: name.into(),
        nickname: None,
        address: None,
        group: group.iter().map(|&part| part.into()).collect(),
        place: place.map(|(x, y)| Place { x, y }),
    }
}

/// Nine desks in three rows, named LAB-1 to LAB-9 from the front left.
fn room() -> Room {
    let pcs = (1..=9u8)
        .map(|id| {
            let at = (f32::from((id - 1) % 3), f32::from((id - 1) / 3));
            let group: &[&str] = if id <= 3 { &["Year 8", "Set 1"] } else { &["Year 8", "Set 2"] };
            pc(id, &format!("LAB-{id}"), group, Some(at))
        })
        .collect();
    let mut room = Room::default();
    room.sync(&ConsoleSettings { pcs, ..ConsoleSettings::default() });
    room
}

/// A board of 1000 by 700 with 200-pixel tiles.
fn metrics(grid: bool) -> Metrics {
    Metrics {
        grid,
        columns: 4,
        tile: 200.0,
        step_x: 214.0,
        step_y: 177.75,
        margin: 24.0,
        head: if grid { 0.0 } else { 44.0 },
        width: 1000.0,
        height: 700.0,
        scroll_x: 0.0,
        scroll_y: 0.0,
    }
}

fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn go_online(room: &mut Room, id: u8) {
    room.apply(
        &ConsoleEvent::Link { pc: key(id), state: LinkState::Online },
        at("2026-12-27T10:00:00Z"),
    );
}

fn report(room: &mut Room, id: u8, status: StudentStatus) {
    room.apply(&ConsoleEvent::Status { pc: key(id), status }, at("2026-12-27T10:00:00Z"));
}

fn views(room: &Room) -> Vec<DeskView> {
    room.views(&TimeZone::UTC, |_| Image::default())
}

fn names(room: &Room) -> Vec<String> {
    views(room).iter().map(|view| view.name.to_string()).collect()
}

#[test]
fn clicking_chooses_one_control_adds_and_shift_covers_an_area() {
    let (mut room, at) = (room(), metrics(false));
    room.press(key(1), false, false, false, &at);
    assert_eq!(room.chosen(), [key(1)]);
    room.press(key(5), true, false, false, &at);
    assert_eq!(room.chosen(), [key(1), key(5)]);
    room.press(key(1), true, false, false, &at);
    assert_eq!(room.chosen(), [key(5)]);

    // From the front left to the middle covers four desks, not a run of five.
    room.press(key(1), false, false, false, &at);
    room.press(key(5), false, true, false, &at);
    assert_eq!(room.chosen(), [key(1), key(2), key(4), key(5)]);
}

#[test]
fn shift_covers_a_run_of_desks_in_the_grid() {
    let (mut room, at) = (room(), metrics(true));
    room.set_grid(true);
    room.press(key(6), false, false, false, &at);
    room.press(key(3), false, true, false, &at);
    assert_eq!(room.chosen(), [key(3), key(4), key(5), key(6)]);
}
