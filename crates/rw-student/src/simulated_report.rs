//! What made-up PCs say about themselves. No such computers, programs or networks exist.

use jiff::Timestamp;
use rw_proto::{
    Account, Computer, Connection, ConnectionKind, Day, HardwareAddress, InstalledProgram,
    KnownNetwork, Membership, Neighbour, Part, PartKind, People, SystemReport, Volume,
    WindowsFacts,
};

const GB: u64 = 1_000_000_000;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

/// Name, version, publisher, and when the school installed it.
const PROGRAMS: [(&str, &str, &str, Day); 14] = [
    ("Browser", "143.0.3650.80", "Openfield", (2026, 12, 9)),
    ("Cloud Backup", "4.12.0", "Nimbus Lane", (2026, 8, 24)),
    ("Code", "1.104.2", "Openfield", (2026, 9, 2)),
    ("Draw", "7.3", "Inkwell Studio", (2026, 8, 24)),
    ("Graphs", "3.9.1", "Plotline Education", (2026, 8, 24)),
    ("Halden Memory Check", "2.0", "Halden", (2026, 8, 17)),
    ("Lab Printer Driver", "11.4.7", "Papertrail", (2026, 8, 25)),
    ("Map Room", "2026.2", "Plotline Education", (2026, 10, 5)),
    ("Music Sketch", "5.1", "Inkwell Studio", (2026, 11, 16)),
    ("Reading Pen", "2.7.3", "Plainwords", (2026, 9, 2)),
    ("Roomwright student PC", env!("CARGO_PKG_VERSION"), "The Roomwright project", (2026, 12, 14)),
    ("Tables", "16.8", "Fairhand", (2026, 8, 24)),
    ("Typing Coach", "8.0.4", "Plainwords", (2026, 9, 14)),
    ("Writer", "16.8", "Fairhand", (2026, 8, 24)),
];

/// The number of a made-up PC's network card. Its first bits say that no manufacturer
/// has given it away.
pub(crate) fn card(seed: u32) -> HardwareAddress {
    let [_, _, a, b] = seed.to_be_bytes();
    HardwareAddress([0x02, 0, 0, 0, a, b])
}

fn address(seed: u32) -> String {
    format!("10.0.4.{}", 20 + seed % 200)
}

/// The report of a school's PC with this name, these parts, and somebody at it.
pub fn made_up_report(seed: u32, name: &str, user: Option<&str>, parts: &[Part]) -> SystemReport {
    let now = Timestamp::now().as_millisecond();
    // Something different for each PC, and always the same.
    let varied = |up_to: u64| {
        let mixed = (u64::from(seed) + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        (mixed ^ (mixed >> 29)) % up_to
    };
    let pc = parts.iter().find(|part| part.kind == PartKind::Pc);
    let memory: u64 =
        parts.iter().filter(|p| p.kind == PartKind::Memory).filter_map(|p| p.size).sum();
    let drive = parts.iter().find(|p| p.kind == PartKind::Drive).and_then(|p| p.size);
    let size = drive.unwrap_or(256 * GB).saturating_sub(GB);

    let own = Volume {
        letter: "C:".into(),
        label: "Windows".into(),
        format: "NTFS".into(),
        size,
        // Every seventh is nearly full.
        free: if seed % 7 == 5 { 9 * GB + varied(GB) } else { size / 3 + varied(size / 3) },
        removable: false,
    };
    let stick = Volume {
        letter: "E:".into(),
        label: "HOMEWORK".into(),
        format: "exFAT".into(),
        size: 32 * GB,
        free: 11 * GB + varied(9 * GB),
        removable: true,
    };
    let cable = Connection {
        name: "Ethernet".into(),
        device: "Fenwick Gigabit Network Card".into(),
        kind: ConnectionKind::Cable,
        hardware: Some(card(seed)),
        is_up: true,
        speed: Some(1_000_000_000),
        addresses: vec![format!("{}/24", address(seed))],
        gateways: vec!["10.0.4.1".into()],
        name_servers: vec!["10.0.4.2".into(), "10.0.4.3".into()],
        automatic: true,
    };
    let [_, _, _, _, a, b] = card(seed).0;
    let wireless = Connection {
        name: "Wi-Fi".into(),
        device: "Orbex Wireless 6E".into(),
        kind: ConnectionKind::Wireless,
        hardware: Some(HardwareAddress([0x06, 0, 0, 0, a, b])),
        automatic: true,
        ..Connection::default()
    };

    let programs = PROGRAMS.iter().map(|&(name, version, publisher, day)| InstalledProgram {
        name: name.into(),
        version: version.into(),
        publisher: publisher.into(),
        installed: Some(day),
        for_one_user: false,
    });
    let game = InstalledProgram {
        name: "Star Hopper".into(),
        version: "1.9.2".into(),
        publisher: "Comet Yard".into(),
        installed: Some((2026, 12, 2)),
        for_one_user: true,
    };
    let mut programs: Vec<_> = programs.chain((seed % 5 == 4).then_some(game)).collect();
    programs.sort_by_cached_key(|program| program.name.to_lowercase());

    let account = |name: &str, full_name: &str| Account {
        name: name.into(),
        full_name: full_name.into(),
        ..Account::default()
    };
    let mut accounts = vec![Account {
        is_admin: true,
        last_sign_in: Some(now - 15 * DAY - varied(9) as i64 * HOUR),
        ..account("itsupport", "School IT")
    }];
    accounts.extend(
        user.map(|user| Account { last_sign_in: Some(now - HOUR / 2), ..account(user, "") }),
    );
    accounts.push(Account { is_admin: true, is_off: true, ..account("Administrator", "") });
    accounts.push(Account { is_off: true, ..account("Guest", "") });

    let network = |name: &str, day| KnownNetwork { name: name.into(), last_used: Some(day) };
    let known = |address: String, hardware| Neighbour { address, hardware };
    let next = if seed % 2 == 0 { seed.saturating_sub(1) } else { seed + 1 };
    SystemReport {
        at: now,
        computer: Computer {
            name: name.to_owned(),
            model: pc.map_or_else(|| "PC".into(), |pc| pc.name.clone()),
            serial: pc.and_then(|pc| pc.serial.clone()),
            processor: "Northgate N5-4400, 3.2 GHz".into(),
            threads: 8,
            memory,
            memory_free: memory / 4 + varied(memory.max(4) / 4),
            firmware: Some("Fenwick 1.18".into()),
            firmware_from: Some((2025, 3, 11)),
        },
        windows: WindowsFacts {
            name: "Windows 11 Education".into(),
            version: "25H2".into(),
            build: "26200.7462".into(),
            installed: Some(1_787_130_000_000),
            started: Some(now - HOUR - varied(40) as i64 * 60_000),
            belongs_to: Some(Membership::Workgroup("CLASSROOM".into())),
        },
        volumes: if seed % 6 == 3 { vec![own, stick] } else { vec![own] },
        connections: vec![cable, wireless],
        programs,
        people: Some(People {
            accounts,
            wireless: vec![
                network("School", (2026, 12, 11)),
                network("Library guests", (2026, 10, 21)),
            ],
            neighbours: vec![
                known("10.0.4.1".into(), HardwareAddress([0x0A, 0, 0, 0, 0, 0x01])),
                known("10.0.4.2".into(), HardwareAddress([0x0A, 0, 0, 0, 0, 0x02])),
                known(address(next), card(next)),
            ],
        }),
        unread: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::made_up_parts;

    #[test]
    fn made_up_pcs_differ_but_not_from_one_time_to_the_next() {
        let report = |seed| {
            let parts = made_up_parts(seed);
            SystemReport { at: 0, ..made_up_report(seed, "LAB", Some("amira.khan"), &parts) }
        };
        let (one, other) = (report(1), report(2));
        assert_eq!(one.volumes, report(1).volumes);
        assert_ne!(one.volumes, other.volumes);
        assert_eq!(one.computer.memory, 16 << 30);
        assert!(one.computer.memory_free < one.computer.memory);
        assert!((1..30).all(|seed| report(seed).volumes.iter().all(|v| v.free < v.size)));
        // These two sit side by side and know each other.
        let next = &one.people.unwrap().neighbours[2];
        assert_eq!(Some(next.hardware), other.connections[0].hardware);
    }
}
