//! What a program expects when a key is pressed.

/// A key that is more than the letter on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key<'a> {
    /// What the key types, such as "a" or "Ä".
    Text(&'a str),
    Enter,
    Backspace,
    Tab,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    /// F1 to F12.
    Function(u8),
}

/// Which keys are down together with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Held {
    /// The number that stands for them, or `None` if there are none.
    fn number(self) -> Option<u8> {
        let number = 1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.control);
        (number > 1).then_some(number)
    }
}

/// The control character of a letter: Ctrl+C is 3.
fn control(letter: char) -> Option<char> {
    let code = match letter.to_ascii_lowercase() {
        letter @ 'a'..='z' => letter as u8 - b'a' + 1,
        ' ' | '@' => 0,
        '[' => 0x1B,
        '\\' => 0x1C,
        ']' => 0x1D,
        '^' => 0x1E,
        '_' | '/' => 0x1F,
        _ => return None,
    };
    Some(char::from(code))
}

/// `cursor_mode` is what a program chooses that wants to tell the arrow keys apart
/// from typed text, such as an editor.
pub(crate) fn encode(key: Key<'_>, held: Held, cursor_mode: bool) -> String {
    let with_escape = |text: &str| match held.alt {
        true => format!("\x1b{text}"),
        false => text.to_owned(),
    };
    let arrow = |last: char| match held.number() {
        Some(number) => format!("\x1b[1;{number}{last}"),
        None if cursor_mode => format!("\x1bO{last}"),
        None => format!("\x1b[{last}"),
    };
    let numbered = |code: u8| match held.number() {
        Some(number) => format!("\x1b[{code};{number}~"),
        None => format!("\x1b[{code}~"),
    };
    match key {
        // AltGr arrives as Ctrl and Alt together, and what it types is just a letter.
        Key::Text(text) if held.control && held.alt => {
            let mut letters = text.chars();
            match (letters.next(), letters.next()) {
                (Some(letter), None) if letter.is_ascii_alphanumeric() => {
                    control(letter).map(|code| format!("\x1b{code}")).unwrap_or_default()
                }
                _ => text.to_owned(),
            }
        }
        Key::Text(text) if held.control => {
            text.chars().next().and_then(control).map(String::from).unwrap_or_default()
        }
        Key::Text(text) => with_escape(text),
        Key::Enter => with_escape("\r"),
        Key::Backspace => with_escape(if held.control { "\x08" } else { "\x7f" }),
        Key::Tab if held.shift => "\x1b[Z".into(),
        Key::Tab => "\t".into(),
        Key::Escape => with_escape("\x1b"),
        Key::Up => arrow('A'),
        Key::Down => arrow('B'),
        Key::Right => arrow('C'),
        Key::Left => arrow('D'),
        Key::Home => arrow('H'),
        Key::End => arrow('F'),
        Key::Insert => numbered(2),
        Key::Delete => numbered(3),
        Key::PageUp => numbered(5),
        Key::PageDown => numbered(6),
        Key::Function(number @ 1..=4) => {
            let last = char::from(b'P' + number - 1);
            match held.number() {
                Some(number) => format!("\x1b[1;{number}{last}"),
                None => format!("\x1bO{last}"),
            }
        }
        // The numbers have gaps, for keys that keyboards no longer have.
        Key::Function(number @ 5..=12) => {
            numbered([15, 17, 18, 19, 20, 21, 23, 24][usize::from(number) - 5])
        }
        Key::Function(_) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTHING: Held = Held { control: false, alt: false, shift: false };
    const CONTROL: Held = Held { control: true, ..NOTHING };
    const ALT: Held = Held { alt: true, ..NOTHING };
    const SHIFT: Held = Held { shift: true, ..NOTHING };

    #[test]
    fn letters_arrive_as_they_are() {
        for text in ["a", "Ä", "好", "{"] {
            assert_eq!(encode(Key::Text(text), NOTHING, false), text);
            assert_eq!(encode(Key::Text(text), SHIFT, false), text);
        }
        // On a German keyboard, { and @ need AltGr.
        let alt_gr = Held { control: true, alt: true, shift: false };
        assert_eq!(encode(Key::Text("{"), alt_gr, false), "{");
        assert_eq!(encode(Key::Text("€"), alt_gr, false), "€");
    }

    #[test]
    fn ctrl_and_alt_change_what_a_letter_means() {
        assert_eq!(encode(Key::Text("c"), CONTROL, false), "\x03");
        assert_eq!(encode(Key::Text("C"), CONTROL, false), "\x03");
        assert_eq!(encode(Key::Text(" "), CONTROL, false), "\0");
        assert_eq!(encode(Key::Text("5"), CONTROL, false), "");
        assert_eq!(encode(Key::Text("x"), ALT, false), "\x1bx");
        let both = Held { control: true, alt: true, shift: false };
        assert_eq!(encode(Key::Text("x"), both, false), "\x1b\x18");
    }

    #[test]
    fn other_keys_have_their_own_words() {
        for (key, plain, with_control) in [
            (Key::Up, "\x1b[A", "\x1b[1;5A"),
            (Key::End, "\x1b[F", "\x1b[1;5F"),
            (Key::Delete, "\x1b[3~", "\x1b[3;5~"),
            (Key::Function(1), "\x1bOP", "\x1b[1;5P"),
            (Key::Function(5), "\x1b[15~", "\x1b[15;5~"),
            (Key::Function(12), "\x1b[24~", "\x1b[24;5~"),
            (Key::Backspace, "\x7f", "\x08"),
            (Key::Enter, "\r", "\r"),
        ] {
            assert_eq!(encode(key, NOTHING, false), plain, "{key:?}");
            assert_eq!(encode(key, CONTROL, false), with_control, "{key:?}");
        }
        assert_eq!(encode(Key::Up, NOTHING, true), "\x1bOA");
        assert_eq!(encode(Key::Tab, SHIFT, false), "\x1b[Z");
        assert_eq!(encode(Key::Function(13), NOTHING, false), "");
    }
}
