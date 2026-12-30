//! The hardware of this PC: what it consists of and what is plugged in.
//!
//! This only reads. Built-in cameras and radios are left out, because a key on a laptop
//! can switch them off, and then they look as if they were gone.

mod devices;
mod drives;
pub(crate) mod firmware;
mod screens;

use rw_proto::{Part, PartKind};

/// Everything that could be found, and the ways of looking that didn't work. Each
/// part's ID begins with the way in which it was found.
pub fn list() -> (Vec<Part>, Vec<&'static str>) {
    let ways = [
        (firmware::WAY, firmware::read()),
        (drives::WAY, drives::read()),
        (devices::USB, devices::plugged_in()),
        (devices::CARD, devices::cards()),
        (devices::DISC, devices::disc_drives()),
        (devices::BATTERY, devices::batteries()),
        (screens::WAY, devices::screens()),
    ];
    let (mut found, mut unread) = (Vec::new(), Vec::new());
    for (way, parts) in ways {
        match parts {
            Some(parts) => found.extend(parts),
            None => unread.push(way),
        }
    }
    if !unread.is_empty() {
        tracing::warn!(?unread, "some of the hardware can't be read");
    }
    (found, unread)
}

fn part(kind: PartKind, way: &str, name: &str, serial: Option<String>) -> Part {
    let serial = serial.as_deref().and_then(real_serial);
    let id = match &serial {
        Some(serial) => format!("{way}:{name}:{serial}"),
        None => format!("{way}:{name}"),
    };
    Part { kind, id, name: name.to_owned(), serial, place: None, size: None }
}

/// Without spaces at the ends and anything that can't be shown. `None` if nothing is
/// left.
pub(crate) fn tidy(text: &str) -> Option<String> {
    const LONGEST: usize = 100;
    let shown: String = text
        .chars()
        .map(|c| if c.is_control() || c == char::REPLACEMENT_CHARACTER { ' ' } else { c })
        .collect();
    let words: Vec<_> = shown.split_whitespace().collect();
    let text: String = words.join(" ").chars().take(LONGEST).collect();
    (!text.is_empty()).then_some(text)
}

/// Many makers leave words in their tables that say nothing about the part.
fn says_nothing(text: &str) -> bool {
    const EMPTY_WORDS: [&str; 16] = [
        "none",
        "n/a",
        "na",
        "unknown",
        "not specified",
        "not available",
        "undefined",
        "default string",
        "to be filled by o.e.m.",
        "system manufacturer",
        "system product name",
        "system version",
        "system serial number",
        "base board serial number",
        "serial number",
        "123456789",
    ];
    EMPTY_WORDS.contains(&text.to_lowercase().as_str())
}

fn real_serial(text: &str) -> Option<String> {
    let text = tidy(text)?;
    let first = text.chars().next()?;
    let is_empty = text.chars().all(|c| c == first) || text.starts_with("SerNum");
    (!is_empty && !says_nothing(&text)).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_are_no_serial_numbers() {
        for text in ["", "  ", "00000000", "FFFFFFFF", "To Be Filled By O.E.M.", "None", "SerNum0"]
        {
            assert_eq!(real_serial(text), None, "{text}");
        }
        assert_eq!(real_serial(" 7XK1Q93\0").as_deref(), Some("7XK1Q93"));
    }

    /// This looks at the PC that runs the test. It says nothing about what it finds.
    #[test]
    fn this_pc_has_hardware_and_it_stays_the_same() {
        let (first, unread) = list();
        assert!(unread.is_empty(), "{unread:?}");
        let count = |kind| first.iter().filter(|part| part.kind == kind).count();
        assert_eq!(count(PartKind::Pc), 1);
        assert!(count(PartKind::Processor) >= 1);
        assert!(count(PartKind::Memory) >= 1 && count(PartKind::Drive) >= 1);
        assert!(
            first
                .iter()
                .filter(|part| part.kind == PartKind::Memory)
                .all(|part| { part.size.is_some_and(|size| size >= 256 << 20) })
        );
        assert!(first.iter().all(|part| !part.name.is_empty() && part.id.contains(':')));
        let (second, _) = list();
        assert!(first == second, "looking twice finds something else");
    }

    /// The way into a real PC is long, but somebody waits for it all the time.
    #[test]
    #[ignore = "measures this PC, which should be doing nothing else"]
    fn looking_takes_no_time() {
        list();
        let start = std::time::Instant::now();
        for _ in 0..20 {
            list();
        }
        println!("{:.1} ms each time", start.elapsed().as_secs_f64() * 1000.0 / 20.0);
        assert!(start.elapsed() < std::time::Duration::from_secs(4));
    }
}
