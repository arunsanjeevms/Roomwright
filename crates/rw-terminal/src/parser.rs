//! Tells text and instructions apart, however the output was cut into pieces.

/// Programs use at most a handful of numbers in one instruction.
const MOST_NUMBERS: usize = 32;
/// Titles are short. Anything longer is only skipped.
const LONGEST_TEXT: usize = 1024;

/// A number in an instruction. 0 and "not given" mean the same almost everywhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Number {
    pub value: u16,
    /// It belongs to the one before, as in `38:2:255:0:0`.
    pub is_detail: bool,
}

/// One thing that a program wants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wish {
    Letter(char),
    /// A control character, such as "new line".
    Control(u8),
    /// `ESC`, perhaps a character in between, and a last one.
    Escape {
        between: Option<u8>,
        last: u8,
    },
    /// `ESC [`, numbers, and a last character that says what to do.
    Order(Order),
    /// `ESC ]`: a number and some text, such as a title for the window.
    Text {
        number: u16,
        text: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Order {
    /// `?`, `>`, `=` or `<` in front of the numbers.
    pub sign: Option<u8>,
    pub numbers: Vec<Number>,
    pub between: Option<u8>,
    pub last: u8,
}

impl Order {
    /// The number at this position, or 0 without one.
    pub fn number(&self, at: usize) -> u16 {
        self.numbers.get(at).map_or(0, |number| number.value)
    }

    /// The same for a count or position, where 0 means 1.
    pub fn count(&self, at: usize) -> usize {
        usize::from(self.number(at).max(1))
    }
}

#[derive(Debug, Default)]
enum State {
    #[default]
    Text,
    Escape(Option<u8>),
    Order {
        order: Order,
        /// It makes no sense, but it still has to be read to its end.
        is_broken: bool,
    },
    /// Up to the end of a text. `None` for a kind that nobody here needs.
    Words {
        text: Option<Vec<u8>>,
        after_escape: bool,
    },
}

#[derive(Debug, Default)]
pub struct Parser {
    state: State,
    /// The beginning of a letter whose other bytes haven't come yet.
    begun: Vec<u8>,
}

/// How many bytes a letter that starts with this one has.
fn length_of(first: u8) -> usize {
    match first {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => 1,
    }
}

impl Parser {
    pub fn take_in(&mut self, bytes: &[u8], mut wish: impl FnMut(Wish)) {
        for &byte in bytes {
            self.next(byte, &mut wish);
        }
    }

    fn next(&mut self, byte: u8, wish: &mut impl FnMut(Wish)) {
        if !self.begun.is_empty() || (byte >= 0x80 && matches!(self.state, State::Text)) {
            return self.letter(byte, wish);
        }
        match &mut self.state {
            State::Words { text, after_escape } => {
                let ends = byte == 0x07 || (*after_escape && byte == b'\\');
                if ends {
                    let text = text.take();
                    self.state = State::Text;
                    if let Some(words) = text.as_deref().and_then(words) {
                        wish(words);
                    }
                } else if *after_escape {
                    // Something else begins, so the text was never finished.
                    self.state = State::Escape(None);
                    self.next(byte, wish);
                } else if byte == 0x1B {
                    *after_escape = true;
                } else if matches!(byte, 0x18 | 0x1A) {
                    self.state = State::Text;
                } else if let Some(text) = text.as_mut().filter(|text| text.len() < LONGEST_TEXT) {
                    text.push(byte);
                }
            }
            // These count wherever they turn up.
            _ if byte == 0x1B => self.state = State::Escape(None),
            _ if matches!(byte, 0x18 | 0x1A) => self.state = State::Text,
            _ if byte < 0x20 => wish(Wish::Control(byte)),
            State::Text if byte != 0x7F => wish(Wish::Letter(char::from(byte))),
            State::Text => {}
            State::Escape(None) if byte == b'[' => {
                self.state = State::Order { order: Order::default(), is_broken: false };
            }
            State::Escape(None) if byte == b']' => {
                self.state = State::Words { text: Some(Vec::new()), after_escape: false };
            }
            State::Escape(None) if matches!(byte, b'P' | b'X' | b'^' | b'_') => {
                self.state = State::Words { text: None, after_escape: false };
            }
            State::Escape(between) => match byte {
                0x20..=0x2F => *between = Some(byte),
                0x30..=0x7E => {
                    let between = *between;
                    self.state = State::Text;
                    wish(Wish::Escape { between, last: byte });
                }
                _ => self.state = State::Text,
            },
            State::Order { order, is_broken } => match byte {
                b'0'..=b'9' if order.between.is_none() => {
                    if order.numbers.is_empty() {
                        order.numbers.push(Number::default());
                    }
                    if let Some(number) = order.numbers.last_mut() {
                        let digit = u16::from(byte - b'0');
                        number.value = number.value.saturating_mul(10).saturating_add(digit);
                    }
                }
                b';' | b':' if order.between.is_none() => {
                    if order.numbers.is_empty() {
                        order.numbers.push(Number::default());
                    }
                    if order.numbers.len() < MOST_NUMBERS {
                        order.numbers.push(Number { value: 0, is_detail: byte == b':' });
                    } else {
                        *is_broken = true;
                    }
                }
                b'<'..=b'?' if order.numbers.is_empty() && order.sign.is_none() => {
                    order.sign = Some(byte);
                }
                0x20..=0x2F => order.between = Some(byte),
                0x40..=0x7E => {
                    order.last = byte;
                    let (order, is_broken) = (std::mem::take(order), *is_broken);
                    self.state = State::Text;
                    if !is_broken {
                        wish(Wish::Order(order));
                    }
                }
                _ => *is_broken = true,
            },
        }
    }

    /// Puts a letter together that has more than one byte.
    fn letter(&mut self, byte: u8, wish: &mut impl FnMut(Wish)) {
        let is_start = !(0x80..=0xBF).contains(&byte);
        if !self.begun.is_empty() && is_start {
            // The one before was never finished.
            self.begun.clear();
            wish(Wish::Letter(char::REPLACEMENT_CHARACTER));
            return self.next(byte, wish);
        }
        self.begun.push(byte);
        if self.begun.len() < length_of(self.begun[0]) {
            return;
        }
        let text = String::from_utf8_lossy(&self.begun);
        let letter = text.chars().next().unwrap_or(char::REPLACEMENT_CHARACTER);
        self.begun.clear();
        wish(Wish::Letter(letter));
    }
}

/// A number, a semicolon and the text itself.
fn words(bytes: &[u8]) -> Option<Wish> {
    let text = String::from_utf8_lossy(bytes);
    let (number, text) = text.split_once(';')?;
    let number = number.parse().ok()?;
    Some(Wish::Text { number, text: text.to_owned() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wishes(pieces: &[&[u8]]) -> Vec<Wish> {
        let (mut parser, mut wishes) = (Parser::default(), Vec::new());
        for piece in pieces {
            parser.take_in(piece, |wish| wishes.push(wish));
        }
        wishes
    }

    fn letters(text: &str) -> Vec<Wish> {
        text.chars().map(Wish::Letter).collect()
    }

    fn numbers(values: &[u16]) -> Vec<Number> {
        values.iter().map(|value| Number { value: *value, is_detail: false }).collect()
    }

    #[test]
    fn text_and_instructions_are_told_apart() {
        let red = Order { numbers: numbers(&[1, 31]), last: b'm', ..Order::default() };
        let mut expected = letters("a");
        expected.push(Wish::Order(red));
        expected.extend(letters("é好"));
        expected.push(Wish::Control(b'\n'));
        expected.push(Wish::Escape { between: Some(b'('), last: b'0' });
        let whole = "a\x1b[1;31mé好\n\x1b(0".as_bytes();
        assert_eq!(wishes(&[whole]), expected);
        // It makes no difference where the output was cut.
        for cut in 1..whole.len() {
            assert_eq!(wishes(&[&whole[..cut], &whole[cut..]]), expected, "cut at {cut}");
        }
        let bytes: Vec<&[u8]> = whole.chunks(1).collect();
        assert_eq!(wishes(&bytes), expected);
    }

    #[test]
    fn titles_end_either_way() {
        let title = |text: &str| Wish::Text { number: 0, text: text.into() };
        assert_eq!(wishes(&[b"\x1b]0;Command Prompt\x07"]), [title("Command Prompt")]);
        assert_eq!(wishes(&[b"\x1b]0;a;b\x1b", b"\\"]), [title("a;b")]);
        // Not finished, because something else came.
        let after = Wish::Escape { between: None, last: b'M' };
        assert_eq!(wishes(&[b"\x1b]0;lost\x1bM"]), [after]);
        // Too long to be a title. What comes after it is fine.
        let long = [b"\x1b]0;".as_slice(), &[b'x'; 5000], b"\x07ok"].concat();
        assert_eq!(wishes(&[&long]).len(), 3);
    }

    #[test]
    fn what_nobody_needs_is_skipped_to_its_end() {
        assert_eq!(wishes(&[b"\x1bPq#0;1;0;0;0\x1b\\ok"]), letters("ok"));
        assert_eq!(wishes(&[b"\x1b_Ga=T\x1b\\ok"]), letters("ok"));
        assert_eq!(wishes(&[b"\x1b[1;2\x18ok"]), letters("ok"));
    }

    #[test]
    fn broken_letters_do_not_swallow_what_follows() {
        let odd = char::REPLACEMENT_CHARACTER;
        assert_eq!(wishes(&[b"\xE5\xA5ok"]), letters(&format!("{odd}ok")));
        assert_eq!(wishes(&[b"\xFFok"]), letters(&format!("{odd}ok")));
        assert_eq!(wishes(&[b"\x80ok"]), letters(&format!("{odd}ok")));
    }

    #[test]
    fn signs_and_details_are_kept() {
        let Wish::Order(order) = &wishes(&[b"\x1b[?25l"])[0] else { panic!("no order") };
        assert_eq!((order.sign, order.number(0), order.last), (Some(b'?'), 25, b'l'));
        let Wish::Order(order) = &wishes(&[b"\x1b[38:2::9m"])[0] else { panic!("no order") };
        let details: Vec<_> = order.numbers.iter().map(|n| (n.value, n.is_detail)).collect();
        assert_eq!(details, [(38, false), (2, true), (0, true), (9, true)]);
        let Wish::Order(order) = &wishes(&[b"\x1b[;5H"])[0] else { panic!("no order") };
        assert_eq!((order.count(0), order.count(1), order.count(2)), (1, 5, 1));
        // Numbers without end don't add up to a crash.
        assert_eq!(wishes(&[b"\x1b[99999999999999999999A"]).len(), 1);
        let many = [b"\x1b[".as_slice(), &b"1;".repeat(500), b"mok"].concat();
        assert_eq!(wishes(&[&many]), letters("ok"));
    }
}
