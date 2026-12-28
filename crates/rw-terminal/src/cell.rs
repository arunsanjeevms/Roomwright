//! One place on the screen.

use std::fmt;

/// A colour as programs name it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Colour {
    /// Whatever text or its background usually looks like.
    #[default]
    Usual,
    /// 0 to 7 are the eight basic colours and 8 to 15 their brighter versions. The
    /// others are a cube of 216 colours and 24 greys.
    Numbered(u8),
    Exact([u8; 3]),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub ink: Colour,
    pub paper: Colour,
    pub bold: bool,
    pub faint: bool,
    pub italic: bool,
    pub underlined: bool,
    pub struck: bool,
    /// Ink and paper change places.
    pub swapped: bool,
    pub hidden: bool,
}

/// How many bytes one place can hold. It is enough for a letter with a few marks.
const MOST: usize = 14;

/// What stands in one place: a letter, and perhaps marks that sit on top of it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Letters {
    bytes: [u8; MOST],
    length: u8,
}

impl Letters {
    pub const BLANK: Self = Self::one(b' ');
    /// The right half of a wide letter.
    pub const HALF: Self = Self { bytes: [0; MOST], length: 0 };

    const fn one(letter: u8) -> Self {
        let mut bytes = [0; MOST];
        bytes[0] = letter;
        Self { bytes, length: 1 }
    }

    /// Adds a letter or mark, or leaves it out if there is no room.
    pub(crate) fn push(&mut self, letter: char) {
        let start = usize::from(self.length);
        let end = start + letter.len_utf8();
        if let Some(room) = self.bytes.get_mut(start..end) {
            letter.encode_utf8(room);
            self.length = end as u8;
        }
    }

    pub fn as_str(&self) -> &str {
        // Only whole letters are ever put in.
        std::str::from_utf8(&self.bytes[..usize::from(self.length)]).unwrap_or_default()
    }

    pub fn is_half(&self) -> bool {
        self.length == 0
    }
}

impl From<char> for Letters {
    fn from(letter: char) -> Self {
        let mut letters = Self::HALF;
        letters.push(letter);
        letters
    }
}

impl fmt::Debug for Letters {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_str().fmt(f)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cell {
    pub letters: Letters,
    pub style: Style,
}

impl Cell {
    /// Nothing but the background that a program has chosen.
    pub fn blank(style: Style) -> Self {
        let style = Style { paper: style.paper, ..Style::default() };
        Self { letters: Letters::BLANK, style }
    }
}

impl Default for Cell {
    fn default() -> Self {
        Self::blank(Style::default())
    }
}
