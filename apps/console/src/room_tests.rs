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
