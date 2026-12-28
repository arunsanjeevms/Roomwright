//! Turns what a mouse and keyboard do in a window into input for another PC.

use std::cell::Cell;

use rw_proto::{InputEvent, PointerButton};
use slint::{
    language::{PointerEventButton, PointerEventKind},
    platform::Key,
};

/// The pointer over a picture of the other PC's screen.
#[derive(Debug, Default)]
pub struct Pointer {
    last: Cell<Option<(u16, u16)>>,
}

impl Pointer {
    /// The pointer moved or a button was used, at a place from 0 to 1. A pointer
    /// that stays where it is says nothing.
    pub fn event(
        &self,
        kind: PointerEventKind,
        button: PointerEventButton,
        (x, y): (f32, f32),
    ) -> Option<InputEvent> {
        let part = |place: f32| (place.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16;
        let (x, y) = (part(x), part(y));
        let was_here = self.last.replace(Some((x, y))) == Some((x, y));
        match (kind, button_of(button)) {
            (PointerEventKind::Move, _) if was_here => None,
            (PointerEventKind::Move, _) => Some(InputEvent::Move { x, y }),
            (PointerEventKind::Down, Some(button)) => {
                Some(InputEvent::Button { button, down: true, x, y })
            }
            (PointerEventKind::Up, Some(button)) => {
                Some(InputEvent::Button { button, down: false, x, y })
            }
            (PointerEventKind::Cancel, _) => Some(InputEvent::ReleaseAll),
            _ => None,
        }
    }

    pub fn forget(&self) {
        self.last.set(None);
    }
}

fn button_of(button: PointerEventButton) -> Option<PointerButton> {
    match button {
        PointerEventButton::Left => Some(PointerButton::Left),
        PointerEventButton::Right => Some(PointerButton::Right),
        PointerEventButton::Middle => Some(PointerButton::Middle),
        PointerEventButton::Back => Some(PointerButton::Back),
        PointerEventButton::Forward => Some(PointerButton::Forward),
        _ => None,
    }
}

/// The wheel was turned by this many logical pixels.
///
/// A notch is 60 of them and 120 units in Windows, which counts sideways the
/// other way round.
pub fn wheel(right: f32, up: f32) -> Option<InputEvent> {
    let units = |amount: f32| (amount * 2.0).round() as i16;
    let (dx, dy) = (units(-right), units(up));
    ((dx, dy) != (0, 0)).then_some(InputEvent::Wheel { dx, dy })
}

/// Which keys are down together with another one.
#[derive(Clone, Copy, Debug, Default)]
pub struct Held {
    pub control: bool,
    pub alt: bool,
    pub windows: bool,
}

/// One key was pressed or let go.
///
/// Letters travel as letters, so they arrive right whatever keyboard either side
/// has. Together with Ctrl or Alt it is the key that counts.
pub fn key(text: &str, down: bool, held: Held) -> Vec<InputEvent> {
    // AltGr arrives as Ctrl and Alt together. What it types is a letter, unless
    // it is one that needs no AltGr.
    let is_plain = text.chars().all(|letter| letter.is_ascii_alphanumeric());
    let is_shortcut =
        held.windows || held.control != held.alt || (held.control && held.alt && is_plain);
    typed(text, down, is_shortcut)
}

fn typed(text: &str, down: bool, is_shortcut: bool) -> Vec<InputEvent> {
    let mut letters = text.chars();
    let (Some(first), rest) = (letters.next(), letters.as_str()) else {
        return Vec::new();
    };
    if rest.is_empty() {
        if let Some(key) = special(first) {
            return vec![InputEvent::Key { key, down }];
        }
        if is_shortcut {
            let key = number_of(first);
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

/// Windows' own number for the key with this character on it.
fn number_of(letter: char) -> Option<u16> {
    match letter {
        letter if letter.is_ascii_alphanumeric() => Some(letter.to_ascii_uppercase() as u16),
        '+' | '=' => Some(0xBB),
        '-' => Some(0xBD),
        ',' => Some(0xBC),
        '.' => Some(0xBE),
        _ => None,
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
pub fn heard(number: u16) -> Option<char> {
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

    const NONE: Held = Held { control: false, alt: false, windows: false };
    const CONTROL: Held = Held { control: true, ..NONE };
    const ALT_GR: Held = Held { control: true, alt: true, ..NONE };

    #[test]
    fn letters_travel_as_letters_and_shortcuts_as_keys() {
        let number = |key, down| InputEvent::Key { key, down };
        assert_eq!(key("é", true, NONE), [InputEvent::Text('é')]);
        assert_eq!(key("é", false, NONE), []);
        assert_eq!(key("c", true, CONTROL), [number(u16::from(b'C'), true)]);
        assert_eq!(key("c", false, CONTROL), [number(u16::from(b'C'), false)]);
        assert_eq!(key("+", true, CONTROL), [number(0xBB, true)]);
        // Nothing useful can be sent, and typing the letter would be wrong.
        assert_eq!(key("ß", true, CONTROL), []);
        assert_eq!(key("", true, NONE), []);
        // What AltGr types is a letter. Ctrl+Alt+T is a shortcut all the same.
        assert_eq!(key("€", true, ALT_GR), [InputEvent::Text('€')]);
        assert_eq!(key("t", true, ALT_GR), [number(u16::from(b'T'), true)]);
    }

    #[test]
    fn keys_that_type_nothing_keep_their_number() {
        for (special, number) in [
            (Key::Return, 0x0D),
            (Key::Escape, 0x1B),
            (Key::Backtab, 0x09),
            (Key::LeftArrow, 0x25),
            (Key::Control, 0xA2),
            (Key::F1, 0x70),
            (Key::F12, 0x7B),
        ] {
            let text = String::from(char::from(special));
            assert_eq!(key(&text, true, NONE), [InputEvent::Key { key: number, down: true }]);
        }
        assert_eq!(heard(0x0D), Some(char::from(Key::Return)));
        assert_eq!(heard(u16::from(b'C')), Some('c'));
    }

    #[test]
    fn the_pointer_speaks_up_only_when_something_happens() {
        let pointer = Pointer::default();
        let left = PointerEventButton::Left;
        let moved = |x, y| pointer.event(PointerEventKind::Move, PointerEventButton::Other, (x, y));
        assert_eq!(moved(0.5, 1.5), Some(InputEvent::Move { x: 32768, y: 65535 }));
        assert_eq!(moved(0.5, 1.0), None, "it hasn't moved");
        let press = pointer.event(PointerEventKind::Down, left, (0.5, 1.0));
        let button = PointerButton::Left;
        assert_eq!(press, Some(InputEvent::Button { button, down: true, x: 32768, y: 65535 }));
        let cancelled = pointer.event(PointerEventKind::Cancel, left, (0.0, 0.0));
        assert_eq!(cancelled, Some(InputEvent::ReleaseAll));
        pointer.forget();
        assert!(moved(0.0, 0.0).is_some());

        assert_eq!(wheel(0.0, 60.0), Some(InputEvent::Wheel { dx: 0, dy: 120 }));
        assert_eq!(wheel(60.0, 0.0), Some(InputEvent::Wheel { dx: -120, dy: 0 }));
        assert_eq!(wheel(0.1, 0.1), None);
    }
}
