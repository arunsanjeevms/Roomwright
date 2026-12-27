//! Keys on their way to a student's PC: what the teacher types while helping, and
//! key sequences written down as text.
//!
//! A sequence has one step per line:
//!
//! ```text
//! Win+R
//! wait 500
//! "notepad"
//! Enter
//! ```

use rw_proto::{InputEvent, KeyStep, Modifiers};
use slint::platform::Key;

const MOST_STEPS: usize = 200;
const LONGEST_WAIT: u16 = 10_000;

/// Windows' own numbers for the keys that have a name.
const NAMED: [(&str, u16); 34] = [
    ("enter", 0x0D),
    ("return", 0x0D),
    ("tab", 0x09),
    ("esc", 0x1B),
    ("escape", 0x1B),
    ("space", 0x20),
    ("backspace", 0x08),
    ("delete", 0x2E),
    ("del", 0x2E),
    ("insert", 0x2D),
    ("home", 0x24),
    ("end", 0x23),
    ("pageup", 0x21),
    ("pagedown", 0x22),
    ("up", 0x26),
    ("down", 0x28),
    ("left", 0x25),
    ("right", 0x27),
    ("printscreen", 0x2C),
    ("pause", 0x13),
    ("menu", 0x5D),
    ("win", 0x5B),
    ("windows", 0x5B),
    ("plus", 0xBB),
    ("minus", 0xBD),
    ("comma", 0xBC),
    ("period", 0xBE),
    ("volumemute", 0xAD),
    ("volumedown", 0xAE),
    ("volumeup", 0xAF),
    ("playpause", 0xB3),
    ("capslock", 0x14),
    ("numlock", 0x90),
    ("scrolllock", 0x91),
];

/// Reads a sequence. The error is a sentence for the teacher.
pub fn parse(text: &str) -> Result<Vec<KeyStep>, String> {
    let mut steps = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        steps.push(step(line).map_err(|problem| format!("Line {}: {problem}.", index + 1))?);
    }
    let waits = steps.iter().map(|step| match step {
        KeyStep::Pause { milliseconds } => u32::from(*milliseconds),
        _ => 0,
    });
    match steps.len() {
        0 => Err("Write down at least one key.".into()),
        1..=MOST_STEPS if waits.sum::<u32>() > u32::from(LONGEST_WAIT) => {
            Err(format!("All waits together can take {} seconds at most.", LONGEST_WAIT / 1000))
        }
        1..=MOST_STEPS => Ok(steps),
        _ => Err(format!("That is too long. {MOST_STEPS} lines are the most.")),
    }
}

fn step(line: &str) -> Result<KeyStep, String> {
    if let Some(rest) = line.strip_prefix('"') {
        return match rest.strip_suffix('"') {
            Some("") | None if rest.len() < 2 => Err("there is no text between the quotes".into()),
            Some(text) => Ok(KeyStep::Text(text.to_owned())),
            None => Err("the text needs a quote at its end as well".into()),
        };
    }
    let mut words = line.split_whitespace();
    if words.next().is_some_and(|word| word.eq_ignore_ascii_case("wait")) {
        let time = words.next().and_then(|time| time.parse::<u16>().ok());
        let milliseconds =
            time.filter(|time| (1..=LONGEST_WAIT).contains(time)).ok_or_else(|| {
                format!("“wait” needs a number of milliseconds from 1 to {LONGEST_WAIT}")
            })?;
        return Ok(KeyStep::Pause { milliseconds });
    }

    let mut parts: Vec<&str> = line.split('+').map(str::trim).collect();
    let last = parts.pop().unwrap_or_default();
    let mut modifiers = Modifiers::default();
    for part in parts {
        let held = match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => &mut modifiers.control,
            "alt" => &mut modifiers.alt,
            "shift" => &mut modifiers.shift,
            "win" | "windows" => &mut modifiers.windows,
            _ => return Err(format!("“{part}” can't be held down. Use Ctrl, Alt, Shift or Win")),
        };
        *held = true;
    }
    let key = named(last).ok_or_else(|| format!("there is no key called “{last}”"))?;
    Ok(KeyStep::Press { modifiers, key })
}

fn named(name: &str) -> Option<u16> {
    let name = name.to_ascii_lowercase().replace([' ', '-'], "");
    let mut letters = name.chars();
    match (letters.next(), letters.as_str()) {
        // Windows numbers these keys like the characters on them.
        (Some(only), "") if only.is_ascii_alphanumeric() => Some(only.to_ascii_uppercase() as u16),
        (Some('f'), number) if (1..=24).contains(&number.parse::<u16>().unwrap_or(0)) => {
            number.parse::<u16>().ok().map(|number| 0x6F + number)
        }
        _ => NAMED.iter().find(|(known, _)| *known == name).map(|(_, key)| *key),
    }
}

/// Turns one key the teacher pressed or let go into what the student's PC should
/// see. `shortcut` says whether Ctrl, Alt or the Windows key is down.
///
/// Letters travel as letters, so they arrive right whatever keyboard either side
/// has. Together with Ctrl or Alt it is the key that counts.
pub fn typed(text: &str, down: bool, shortcut: bool) -> Vec<InputEvent> {
    let mut letters = text.chars();
    let (Some(first), rest) = (letters.next(), letters.as_str()) else {
        return Vec::new();
    };
    if rest.is_empty() {
        if let Some(key) = special(first) {
            return vec![InputEvent::Key { key, down }];
        }
        if shortcut {
            let key = named(text).or(match first {
                '+' | '=' => Some(0xBB),
                '-' => Some(0xBD),
                ',' => Some(0xBC),
                '.' => Some(0xBE),
                _ => None,
            });
            return key.map(|key| InputEvent::Key { key, down }).into_iter().collect();
        }
    }
    // A letter is typed once, when its key goes down.
    if down {
        text.chars().filter(|letter| !letter.is_control()).map(InputEvent::Text).collect()
    } else {
        Vec::new()
    }
}

/// Slint sends keys that type nothing as characters of its own. Each is here with
/// the number Windows gives it.
const SPECIAL: [(Key, u16); 39] = [
    (Key::Backspace, 0x08),
    (Key::Tab, 0x09),
    // Shift is on its way already.
    (Key::Backtab, 0x09),
    (Key::Return, 0x0D),
    (Key::Escape, 0x1B),
    (Key::Delete, 0x2E),
    (Key::Insert, 0x2D),
    (Key::Home, 0x24),
    (Key::End, 0x23),
    (Key::PageUp, 0x21),
    (Key::PageDown, 0x22),
    (Key::UpArrow, 0x26),
    (Key::DownArrow, 0x28),
    (Key::LeftArrow, 0x25),
    (Key::RightArrow, 0x27),
    (Key::Shift, 0xA0),
    (Key::ShiftR, 0xA1),
    (Key::Control, 0xA2),
    (Key::ControlR, 0xA3),
    (Key::Alt, 0xA4),
    (Key::AltGr, 0xA5),
    (Key::Meta, 0x5B),
    (Key::MetaR, 0x5C),
    (Key::CapsLock, 0x14),
    (Key::Menu, 0x5D),
    (Key::Pause, 0x13),
    (Key::ScrollLock, 0x91),
    (Key::F1, 0x70),
    (Key::F2, 0x71),
    (Key::F3, 0x72),
    (Key::F4, 0x73),
    (Key::F5, 0x74),
    (Key::F6, 0x75),
    (Key::F7, 0x76),
    (Key::F8, 0x77),
    (Key::F9, 0x78),
    (Key::F10, 0x79),
    (Key::F11, 0x7A),
    (Key::F12, 0x7B),
];

fn special(letter: char) -> Option<u16> {
    let found = SPECIAL.into_iter().find(|(key, _)| char::from(*key) == letter);
    found.map(|(_, number)| number)
}

/// The other way round: how a made-up PC hears about a key.
pub(crate) fn heard(number: u16) -> Option<char> {
    if let Some((key, _)) = SPECIAL.into_iter().find(|(_, own)| *own == number) {
        return Some(key.into());
    }
    match (number, u8::try_from(number).ok()?) {
        (_, letter @ (b'A'..=b'Z' | b'0'..=b'9')) => Some(letter.to_ascii_lowercase().into()),
        (0x20, _) => Some(' '),
        (0xBB, _) => Some('+'),
        (0xBD, _) => Some('-'),
        (0xBC, _) => Some(','),
        (0xBE, _) => Some('.'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(modifiers: Modifiers, key: u16) -> KeyStep {
        KeyStep::Press { modifiers, key }
    }

    #[test]
    fn a_sequence_is_read_line_by_line() {
        let text =
            "Win+R\n\n  wait 500\n\"notepad \"best\" file\"\nenter\nCtrl + Shift+ s\nF11\nWin";
        let windows = Modifiers { windows: true, ..Modifiers::default() };
        let both = Modifiers { control: true, shift: true, ..Modifiers::default() };
        assert_eq!(
            parse(text).unwrap(),
            [
                press(windows, u16::from(b'R')),
                KeyStep::Pause { milliseconds: 500 },
                KeyStep::Text("notepad \"best\" file".into()),
                press(Modifiers::default(), 0x0D),
                press(both, u16::from(b'S')),
                press(Modifiers::default(), 0x7A),
                press(Modifiers::default(), 0x5B),
            ]
        );
    }

    #[test]
    fn mistakes_are_explained_with_their_line() {
        for (text, expected) in [
            ("", "Write down at least one key."),
            ("Enter\nEntre", "Line 2: there is no key called “Entre”."),
            ("Strg+C", "Line 1: “Strg” can't be held down. Use Ctrl, Alt, Shift or Win."),
            ("\"hello", "Line 1: the text needs a quote at its end as well."),
            ("\"\"", "Line 1: there is no text between the quotes."),
            ("\"", "Line 1: there is no text between the quotes."),
            ("wait", "Line 1: “wait” needs a number of milliseconds from 1 to 10000."),
            ("wait 90000", "Line 1: “wait” needs a number of milliseconds from 1 to 10000."),
            ("wait 6000\nwait 6000", "All waits together can take 10 seconds at most."),
            ("Ctrl+", "Line 1: there is no key called “”."),
            ("F25", "Line 1: there is no key called “F25”."),
        ] {
            assert_eq!(parse(text).unwrap_err(), expected, "{text:?}");
        }
        assert!(parse(&"a\n".repeat(MOST_STEPS)).is_ok());
        assert!(parse(&"a\n".repeat(MOST_STEPS + 1)).unwrap_err().starts_with("That is too long"));
    }

    #[test]
    fn letters_travel_as_letters_and_shortcuts_as_keys() {
        let key = |key, down| InputEvent::Key { key, down };
        assert_eq!(typed("é", true, false), [InputEvent::Text('é')]);
        assert_eq!(typed("é", false, false), []);
        assert_eq!(typed("c", true, true), [key(u16::from(b'C'), true)]);
        assert_eq!(typed("c", false, true), [key(u16::from(b'C'), false)]);
        assert_eq!(typed("+", true, true), [key(0xBB, true)]);
        // Nothing useful can be sent, and typing the letter would be wrong.
        assert_eq!(typed("ß", true, true), []);
        assert_eq!(typed("", true, false), []);
    }

    #[test]
    fn keys_that_type_nothing_keep_their_number() {
        let sent = |special: Key| typed(&String::from(char::from(special)), true, false);
        for (special, key) in [
            (Key::Return, 0x0D),
            (Key::Escape, 0x1B),
            (Key::Backtab, 0x09),
            (Key::LeftArrow, 0x25),
            (Key::Control, 0xA2),
            (Key::F1, 0x70),
            (Key::F12, 0x7B),
        ] {
            assert_eq!(sent(special), [InputEvent::Key { key, down: true }]);
        }
    }
}
