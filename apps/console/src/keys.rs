//! Key sequences written down as text, one step per line:
//!
//! ```text
//! Win+R
//! wait 500
//! "notepad"
//! Enter
//! ```

use rw_proto::{KeyStep, Modifiers};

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
}
