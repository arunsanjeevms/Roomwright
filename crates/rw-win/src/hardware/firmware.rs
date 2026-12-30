//! What the PC's firmware says about its parts: the PC itself, the mainboard,
//! processors and memory. The tables follow the SMBIOS standard of the DMTF.

use rw_proto::{Day, Part, PartKind};
use windows::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};

use super::{part, says_nothing, tidy};

pub(super) const WAY: &str = "board";
const MB: u64 = 1024 * 1024;

/// `None` if the firmware can't be asked.
pub(super) fn read() -> Option<Vec<Part>> {
    let parts = parts(&table()?);
    (!parts.is_empty()).then_some(parts)
}

/// What the firmware says about itself: who made it, which one it is, and from when.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Firmware {
    pub name: Option<String>,
    pub from: Option<Day>,
}

/// The PC itself, and its firmware. `None` if that can't be asked.
pub(crate) fn about() -> Option<(Part, Firmware)> {
    described_pc(&table()?)
}

fn described_pc(table: &[u8]) -> Option<(Part, Firmware)> {
    let entries = entries(table);
    let find = |kind| entries.iter().find(|entry| entry.kind == kind);
    let firmware = find(0).map_or_else(Firmware::default, |entry| {
        let name = joined(entry.text(4), entry.text(5), "");
        let from = entry.text(8).and_then(|day| day_in(&day));
        Firmware { name: (!name.is_empty()).then_some(name), from }
    });
    Some((described(find(1)?)?, firmware))
}

/// Firmware writes the month first, then the day and the year.
fn day_in(text: &str) -> Option<Day> {
    let mut numbers = text.split('/').map(|number| number.trim().parse::<i16>());
    let (month, day, year) = (numbers.next()?.ok()?, numbers.next()?.ok()?, numbers.next()?.ok()?);
    let year = if year < 100 { 2000 + year } else { year };
    let is_day = (1..=12).contains(&month) && (1..=31).contains(&day) && year >= 1980;
    is_day.then_some((year, month as i8, day as i8))
}

fn table() -> Option<Vec<u8>> {
    // SAFETY: without a buffer it only says how much there is.
    let size = unsafe { GetSystemFirmwareTable(RSMB, 0, None) };
    let mut buffer = vec![0u8; size as usize];
    // SAFETY: the buffer knows its own size.
    let filled = unsafe { GetSystemFirmwareTable(RSMB, 0, Some(&mut buffer)) } as usize;
    // Eight bytes about the tables come first, the last four of them their length.
    buffer.get(8..filled.min(buffer.len())).map(<[u8]>::to_vec)
}

/// One entry of the table: fixed fields, and texts that these refer to by number.
struct Entry<'a> {
    kind: u8,
    fields: &'a [u8],
    texts: &'a [u8],
}

impl Entry<'_> {
    fn byte(&self, at: usize) -> Option<u8> {
        self.fields.get(at).copied()
    }

    fn word(&self, at: usize) -> Option<u16> {
        let bytes = self.fields.get(at..at + 2)?;
        Some(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn double(&self, at: usize) -> Option<u32> {
        let bytes = self.fields.get(at..at + 4)?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// The text that the number at this place stands for, if it says anything.
    fn text(&self, at: usize) -> Option<String> {
        let number = usize::from(self.byte(at)?).checked_sub(1)?;
        let text = self.texts.split(|byte| *byte == 0).nth(number)?;
        tidy(&String::from_utf8_lossy(text)).filter(|text| !says_nothing(text))
    }
}

fn entries(mut table: &[u8]) -> Vec<Entry<'_>> {
    let mut entries = Vec::new();
    while let [kind, length, ..] = *table {
        let length = usize::from(length);
        if length < 4 || length > table.len() {
            break;
        }
        let (fields, rest) = table.split_at(length);
        // Two zeros end the texts, also if there is none.
        let Some(end) = rest.windows(2).position(|pair| pair == [0, 0]) else { break };
        entries.push(Entry { kind, fields, texts: &rest[..end] });
        table = &rest[end + 2..];
        if kind == 127 {
            break;
        }
    }
    entries
}

fn joined(maker: Option<String>, model: Option<String>, otherwise: &str) -> String {
    match (maker, model) {
        (Some(maker), Some(model)) if model.to_lowercase().starts_with(&maker.to_lowercase()) => {
            model
        }
        (Some(maker), Some(model)) => format!("{maker} {model}"),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => otherwise.to_owned(),
    }
}

fn parts(table: &[u8]) -> Vec<Part> {
    entries(table).iter().filter_map(described).collect()
}

fn described(entry: &Entry<'_>) -> Option<Part> {
    match entry.kind {
        1 => {
            let maker = entry.text(4);
            // The name that people know stands somewhere else on these.
            let is_lenovo = maker.as_ref().is_some_and(|m| m.eq_ignore_ascii_case("lenovo"));
            let known_as = entry.text(6).filter(|_| is_lenovo);
            let name = joined(maker, known_as.or_else(|| entry.text(5)), "PC");
            Some(part(PartKind::Pc, WAY, &name, entry.text(7)))
        }
        2 => {
            let name = joined(entry.text(4), entry.text(5), "Mainboard");
            Some(part(PartKind::Board, WAY, &name, entry.text(7)))
        }
        4 => {
            // The bit says that something is in the socket.
            let is_there = entry.byte(0x18).is_none_or(|status| status & 0x40 != 0);
            let name = entry.text(0x10).or_else(|| entry.text(7))?;
            let mut found = part(PartKind::Processor, WAY, &name, None);
            found.place = entry.text(4);
            is_there.then_some(found)
        }
        17 => {
            let size = memory_size(entry)?;
            let kind = memory_type(entry.byte(0x12).unwrap_or_default());
            let speed = entry.word(0x15).filter(|speed| !matches!(speed, 0 | 0xFFFF));
            let maker = entry.text(0x17);
            let model = entry.text(0x1A);
            let kind = match speed {
                Some(speed) => format!("{kind}-{speed}"),
                None => kind.to_owned(),
            };
            let name = joined(maker, model, "");
            let name = if name.is_empty() { kind } else { format!("{name} ({kind})") };
            let mut found = part(PartKind::Memory, WAY, &name, entry.text(0x18));
            // Without a serial number at least the size tells modules apart.
            found.id = format!("{}:{}", found.id, size / MB);
            found.place = entry.text(0x10).or_else(|| entry.text(0x11));
            found.size = Some(size);
            Some(found)
        }
        _ => None,
    }
}

/// In bytes, or `None` if the slot is empty.
fn memory_size(entry: &Entry<'_>) -> Option<u64> {
    match entry.word(0x0C)? {
        0 | 0xFFFF => None,
        // It doesn't fit, so it is somewhere else, in megabytes.
        0x7FFF => Some(u64::from(entry.double(0x1C)? & 0x7FFF_FFFF) * MB),
        size if size & 0x8000 != 0 => Some(u64::from(size & 0x7FFF) * 1024),
        size => Some(u64::from(size) * MB),
    }
}

fn memory_type(number: u8) -> &'static str {
    match number {
        0x18 => "DDR3",
        0x1A => "DDR4",
        0x1B => "LPDDR",
        0x1C => "LPDDR2",
        0x1D => "LPDDR3",
        0x1E => "LPDDR4",
        0x22 => "DDR5",
        0x23 => "LPDDR5",
        0x13 => "DDR2",
        0x12 => "DDR",
        _ => "Memory",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pc_and_its_firmware_are_known_by_name() {
        let mut table = entry(
            0,
            0x18,
            &[(4, &[1]), (5, &[2]), (8, &[3])],
            &["Halden Firmware", "1.42", "09/03/2025"],
        );
        let pc: &[(usize, &[u8])] = &[(4, &[1]), (5, &[2]), (6, &[3]), (7, &[4])];
        table.extend(entry(1, 0x1B, pc, &["Lenovo", "21XX0001", "ThinkBook 14", "PF0TEST1"]));
        let (found, firmware) = described_pc(&table).unwrap();
        assert_eq!(found.name, "Lenovo ThinkBook 14");
        assert_eq!(found.serial.as_deref(), Some("PF0TEST1"));
        assert_eq!(firmware.name.as_deref(), Some("Halden Firmware 1.42"));
        assert_eq!(firmware.from, Some((2025, 9, 3)));
        let alone = entry(1, 0x1B, pc, &["Orbex", "Desk 5", "v2", "OX-55-1"]);
        let (found, firmware) = described_pc(&alone).unwrap();
        assert_eq!((found.name.as_str(), firmware), ("Orbex Desk 5", Firmware::default()));
        assert_eq!(described_pc(&[]), None);
        assert_eq!(day_in("03/21/24"), Some((2024, 3, 21)));
        assert!(
            ["", "2024-03-21", "21/03/2024", "a/b/c"].iter().all(|text| day_in(text).is_none())
        );
    }

    /// Builds an entry with these fields after the usual four bytes.
    fn entry(kind: u8, length: u8, fields: &[(usize, &[u8])], texts: &[&str]) -> Vec<u8> {
        let mut bytes = vec![0; usize::from(length)];
        (bytes[0], bytes[1]) = (kind, length);
        for (at, value) in fields {
            bytes[*at..*at + value.len()].copy_from_slice(value);
        }
        for text in texts {
            bytes.extend(text.as_bytes());
            bytes.push(0);
        }
        bytes.extend(if texts.is_empty() { &[0, 0][..] } else { &[0][..] });
        bytes
    }

    fn module(size: u16, extended: u32, texts: &[&str]) -> Vec<u8> {
        let fields: &[(usize, &[u8])] = &[
            (0x0C, &size.to_le_bytes()),
            (0x10, &[1]),
            (0x12, &[0x1A]),
            (0x15, &3200u16.to_le_bytes()),
            (0x17, &[2]),
            (0x18, &[3]),
            (0x1A, &[4]),
            (0x1C, &extended.to_le_bytes()),
        ];
        entry(17, 0x28, fields, texts)
    }

    #[test]
    fn every_module_is_told_apart() {
        let texts = |place, serial| [place, "Kingston ", serial, "KF432C16BB/8   "];
        let table = [
            entry(0, 24, &[], &["Some BIOS"]),
            entry(1, 27, &[(4, &[1, 2, 0, 3])], &["Dell Inc.", "OptiPlex 7090", "7XK1Q93"]),
            module(8192, 0, &texts("DIMM A1", "1A2B3C4D")),
            module(8192, 0, &texts("DIMM B1", "00000000")),
            // An empty slot, and a module that is too large for the usual field.
            module(0, 0, &texts("DIMM A2", "None")),
            module(0x7FFF, 32 * 1024, &texts("DIMM B2", "99")),
            entry(127, 4, &[], &[]),
            module(8192, 0, &texts("after the end", "1")),
        ]
        .concat();
        let parts = parts(&table);
        assert_eq!(parts.len(), 4);
        assert_eq!(
            (parts[0].kind, parts[0].name.as_str()),
            (PartKind::Pc, "Dell Inc. OptiPlex 7090")
        );
        assert_eq!(parts[0].serial.as_deref(), Some("7XK1Q93"));
        let first = &parts[1];
        assert_eq!(first.name, "Kingston KF432C16BB/8 (DDR4-3200)");
        assert_eq!((first.serial.as_deref(), first.size), (Some("1A2B3C4D"), Some(8192 * MB)));
        assert_eq!(first.place.as_deref(), Some("DIMM A1"));
        // Nothing but zeros is no serial number.
        assert_eq!(parts[2].serial, None);
        assert_ne!(parts[1].id, parts[2].id);
        assert_eq!(parts[3].size, Some(32 * 1024 * MB));
    }

    #[test]
    fn words_that_say_nothing_are_no_names() {
        let named = |maker, model| {
            parts(&module(8192, 0, &["Default string", maker, "None", model])).remove(0)
        };
        assert_eq!(
            named("Microsoft Corporation", "None").name,
            "Microsoft Corporation (DDR4-3200)"
        );
        assert_eq!(named("Unknown", "Not Specified").name, "DDR4-3200");
        assert_eq!(named("Unknown", "KF432").place, None);
        let pc: &[(usize, &[u8])] = &[(4, &[1]), (5, &[2]), (7, &[3])];
        let texts = ["System manufacturer", "System Product Name", "System Serial Number"];
        let found = parts(&entry(1, 0x1B, pc, &texts)).remove(0);
        assert_eq!((found.name.as_str(), found.serial), ("PC", None));
    }

    #[test]
    fn a_broken_table_does_no_harm() {
        let whole = module(8192, 0, &["DIMM A1", "Kingston", "1A2B", "KF432"]);
        for end in 0..whole.len() {
            assert!(parts(&whole[..end]).len() <= 1);
        }
        assert!(parts(&[17, 0, 0, 0, 0, 0]).is_empty());
        assert!(parts(&[17, 200, 0, 0, 0, 0]).is_empty());
    }
}
