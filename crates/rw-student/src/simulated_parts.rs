//! The hardware of made-up PCs. No such makers exist.

use rw_proto::{Part, PartKind};

const GB: u64 = 1 << 30;

/// What a school would buy, with serial numbers of its own for each PC.
pub fn made_up_parts(seed: u32) -> Vec<Part> {
    let serial = |prefix: &str| format!("{prefix}{:06}", 104_729 * (u64::from(seed) + 1) % 999_983);
    let inside = |kind, way: &str, name: &str, prefix: &str| {
        let serial = serial(prefix);
        let id = format!("{way}:{name}:{serial}");
        Part { kind, id, name: name.into(), serial: Some(serial), place: None, size: None }
    };
    let memory = |place: &str, prefix| Part {
        place: Some(place.into()),
        size: Some(8 * GB),
        ..inside(PartKind::Memory, "board", "Halden DDR4-3200", prefix)
    };
    let plugged_in = |kind, name: &str| {
        let (id, name) = (format!("usb:{name}"), name.into());
        Part { kind, id, name, serial: None, place: None, size: None }
    };
    vec![
        inside(PartKind::Pc, "board", "Fenwick Study 40", "FS4"),
        memory("DIMM A1", "H8A"),
        memory("DIMM B1", "H8B"),
        Part {
            size: Some(512_000_000_000),
            ..inside(PartKind::Drive, "drive", "Orbex S500", "OX")
        },
        inside(PartKind::Screen, "screen", "Fenwick View 24", "FV"),
        plugged_in(PartKind::Keyboard, "Tapwell K20"),
        plugged_in(PartKind::Mouse, "Tapwell M10"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pc_has_parts_of_its_own() {
        let (one, other) = (made_up_parts(1), made_up_parts(2));
        for (a, b) in one.iter().zip(&other) {
            assert_eq!(a.id == b.id, a.serial.is_none(), "{} and {}", a.id, b.id);
        }
        assert_ne!(one[1].id, one[2].id);
    }
}
