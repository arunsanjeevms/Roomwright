//! What a key does while the window with a command line has the keyboard. Most go to
//! the other PC, and a few belong to this one.

use rw_terminal::{Held, Key};
use slint::platform::Key as Special;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pressed<'a> {
    Send(Key<'a>),
    Copy,
    Paste,
    MarkAll,
    ForgetMark,
    /// So many lines further down.
    Lines(i64),
    Pages(i64),
    Start,
    End,
    Nothing,
}

const SPECIAL: [(Special, Key<'static>); 27] = [
    (Special::Return, Key::Enter),
    (Special::Backspace, Key::Backspace),
    (Special::Tab, Key::Tab),
    // Shift is held, too.
    (Special::Backtab, Key::Tab),
    (Special::Escape, Key::Escape),
    (Special::UpArrow, Key::Up),
    (Special::DownArrow, Key::Down),
    (Special::LeftArrow, Key::Left),
    (Special::RightArrow, Key::Right),
    (Special::Home, Key::Home),
    (Special::End, Key::End),
    (Special::PageUp, Key::PageUp),
    (Special::PageDown, Key::PageDown),
    (Special::Insert, Key::Insert),
    (Special::Delete, Key::Delete),
    (Special::F1, Key::Function(1)),
    (Special::F2, Key::Function(2)),
    (Special::F3, Key::Function(3)),
    (Special::F4, Key::Function(4)),
    (Special::F5, Key::Function(5)),
    (Special::F6, Key::Function(6)),
    (Special::F7, Key::Function(7)),
    (Special::F8, Key::Function(8)),
    (Special::F9, Key::Function(9)),
    (Special::F10, Key::Function(10)),
    (Special::F11, Key::Function(11)),
    (Special::F12, Key::Function(12)),
];

/// What this key types, or which one it is. `None` for Shift and the like alone.
fn key(text: &str) -> Option<Key<'_>> {
    let mut letters = text.chars();
    let first = letters.next()?;
    if let Some((_, key)) = SPECIAL.into_iter().find(|(special, _)| char::from(*special) == first) {
        return Some(key);
    }
    // Slint has a letter of its own for each key that types nothing.
    let is_typed = !first.is_control() && !('\u{F700}'..='\u{F8FF}').contains(&first);
    is_typed.then_some(Key::Text(text))
}

pub fn pressed(text: &str, held: Held, has_mark: bool) -> Pressed<'_> {
    let Some(key) = key(text) else { return Pressed::Nothing };
    let Held { control, alt, shift } = held;
    match key {
        // AltGr arrives as Ctrl and Alt together, and types a letter.
        Key::Text(letter) if control && !alt => match letter.to_ascii_lowercase().as_str() {
            // Without anything to copy it stops the program that runs there.
            "c" if shift || has_mark => Pressed::Copy,
            "v" => Pressed::Paste,
            "a" if shift => Pressed::MarkAll,
            _ => Pressed::Send(key),
        },
        // Windows does something with these two itself.
        Key::Text(" ") | Key::Function(4) if alt && !control => Pressed::Nothing,
        Key::Escape if has_mark => Pressed::ForgetMark,
        Key::Insert if control && !shift => Pressed::Copy,
        Key::Insert if shift && !control => Pressed::Paste,
        Key::PageUp if shift => Pressed::Pages(-1),
        Key::PageDown if shift => Pressed::Pages(1),
        Key::Up if shift && control => Pressed::Lines(-1),
        Key::Down if shift && control => Pressed::Lines(1),
        Key::Home if shift && control => Pressed::Start,
        Key::End if shift && control => Pressed::End,
        _ => Pressed::Send(key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTHING: Held = Held { control: false, alt: false, shift: false };
    const CONTROL: Held = Held { control: true, ..NOTHING };
    const SHIFT: Held = Held { shift: true, ..NOTHING };
    const ALT: Held = Held { alt: true, ..NOTHING };
    const BOTH: Held = Held { control: true, shift: true, alt: false };

    fn special(key: Special) -> String {
        char::from(key).to_string()
    }

    #[test]
    fn most_keys_go_to_the_other_pc() {
        for text in ["a", "Ä", "好", " ", "{"] {
            assert_eq!(pressed(text, NOTHING, false), Pressed::Send(Key::Text(text)));
        }
        let enter = special(Special::Return);
        assert_eq!(pressed(&enter, NOTHING, true), Pressed::Send(Key::Enter));
        let back = special(Special::Backtab);
        assert_eq!(pressed(&back, SHIFT, false), Pressed::Send(Key::Tab));
        let help = special(Special::F1);
        assert_eq!(pressed(&help, NOTHING, false), Pressed::Send(Key::Function(1)));
        let up = special(Special::UpArrow);
        assert_eq!(pressed(&up, NOTHING, false), Pressed::Send(Key::Up));
    }

    #[test]
    fn a_key_that_is_only_held_does_nothing() {
        for key in [
            Special::Shift,
            Special::ShiftR,
            Special::Control,
            Special::ControlR,
            Special::Alt,
            Special::AltGr,
            Special::Meta,
            Special::CapsLock,
            Special::Menu,
            Special::Pause,
            Special::ScrollLock,
            Special::F13,
        ] {
            assert_eq!(pressed(&special(key), NOTHING, false), Pressed::Nothing, "{key:?}");
        }
        assert_eq!(pressed("", NOTHING, false), Pressed::Nothing);
    }

    #[test]
    fn ctrl_c_copies_what_is_marked_and_stops_a_program_otherwise() {
        assert_eq!(pressed("c", CONTROL, false), Pressed::Send(Key::Text("c")));
        assert_eq!(pressed("c", CONTROL, true), Pressed::Copy);
        assert_eq!(pressed("C", BOTH, false), Pressed::Copy);
        assert_eq!(pressed("v", CONTROL, false), Pressed::Paste);
        assert_eq!(pressed("a", CONTROL, true), Pressed::Send(Key::Text("a")));
        assert_eq!(pressed("A", BOTH, false), Pressed::MarkAll);
        let insert = special(Special::Insert);
        assert_eq!(pressed(&insert, CONTROL, false), Pressed::Copy);
        assert_eq!(pressed(&insert, SHIFT, false), Pressed::Paste);
        assert_eq!(pressed(&insert, NOTHING, false), Pressed::Send(Key::Insert));
        // On a Polish keyboard, ć needs AltGr and C.
        let alt_gr = Held { control: true, alt: true, shift: false };
        assert_eq!(pressed("ć", alt_gr, true), Pressed::Send(Key::Text("ć")));
    }

    #[test]
    fn shift_looks_back_and_windows_keeps_its_own_keys() {
        let (up, page) = (special(Special::UpArrow), special(Special::PageUp));
        assert_eq!(pressed(&page, SHIFT, false), Pressed::Pages(-1));
        assert_eq!(pressed(&page, NOTHING, false), Pressed::Send(Key::PageUp));
        assert_eq!(pressed(&up, BOTH, false), Pressed::Lines(-1));
        assert_eq!(pressed(&up, SHIFT, false), Pressed::Send(Key::Up));
        let escape = special(Special::Escape);
        assert_eq!(pressed(&escape, NOTHING, true), Pressed::ForgetMark);
        assert_eq!(pressed(&escape, NOTHING, false), Pressed::Send(Key::Escape));
        assert_eq!(pressed(&special(Special::F4), ALT, false), Pressed::Nothing);
        assert_eq!(pressed(" ", ALT, false), Pressed::Nothing);
        assert_eq!(pressed("d", ALT, false), Pressed::Send(Key::Text("d")));
    }
}
