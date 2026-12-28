//! Follows what programs write, and knows what every place looks like.

use std::{
    collections::VecDeque,
    ops::{Range, RangeInclusive},
};

use unicode_width::UnicodeWidthChar;

use crate::{
    Held, Key,
    cell::{Cell, Colour, Letters, Style},
    keys,
    parser::{Number, Order, Parser, Wish},
};

/// So many lines that have scrolled away can still be read.
const MOST_LINES: usize = 5_000;
const TAB: usize = 8;
const SMALLEST: Size = Size { columns: 2, rows: 1 };
const LONGEST_TITLE: usize = 200;

/// How many letters fit side by side, and how many lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub columns: u16,
    pub rows: u16,
}

/// A place in everything that was written so far. Lines keep their number when they
/// scroll away.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub line: u64,
    pub column: u16,
}

/// How letters get on with their neighbours.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fit {
    /// The font of a command line has them, and they are all equally wide there.
    Usual,
    /// Those of a word join up, or are read from right to left.
    Joined,
    /// Another font has to help out. They may be wider or narrower than their place,
    /// so they must not push others out of theirs.
    Alone,
}

impl Fit {
    fn of(letters: &str) -> Self {
        let are_all = |fits: fn(char) -> bool| letters.chars().all(fits);
        if are_all(|letter| matches!(letter, ' '..='\u{52F}' | '\u{2500}'..='\u{259F}'))
            && are_all(|letter| !matches!(letter, '\u{300}'..='\u{36F}'))
        {
            Self::Usual
        } else if are_all(|letter| matches!(letter, '\u{590}'..='\u{109F}')) {
            Self::Joined
        } else {
            Self::Alone
        }
    }
}

/// Letters side by side that look the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub column: u16,
    /// How many places it takes up.
    pub columns: u16,
    pub text: String,
    pub style: Style,
}

#[derive(Clone, Debug, Default)]
struct Row {
    /// On the screen there is one for every column. A line that has scrolled away
    /// goes without the blank ones at its end.
    cells: Vec<Cell>,
    /// The text was too long for one line and goes on in the next.
    goes_on: bool,
}

impl Row {
    fn blank(columns: usize, style: Style) -> Self {
        Self { cells: vec![Cell::blank(style); columns], goes_on: false }
    }

    fn fit(&mut self, columns: usize) {
        if self.cells.len() > columns {
            self.goes_on = false;
        }
        self.cells.resize(columns, Cell::default());
        // Half a letter at the end is none.
        if let [.., last] = self.cells.as_mut_slice()
            && last.letters != Letters::BLANK
            && UnicodeWidthChar::width(last.letters.as_str().chars().next().unwrap_or(' '))
                == Some(2)
        {
            *last = Cell::default();
        }
    }

    fn is_blank(&self) -> bool {
        self.cells.iter().all(|cell| *cell == Cell::default())
    }

    /// How many places are in use, from the left.
    fn used(&self) -> usize {
        let last = self.cells.iter().rposition(|cell| *cell != Cell::default());
        last.map_or(0, |last| last + 1)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Cursor {
    row: usize,
    column: usize,
    /// The last letter filled the line. The next one goes onto a new line, but only
    /// once it comes.
    is_full: bool,
}

/// Which letters the keys stand for. Some programs draw lines with "lqqk".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Charsets {
    draws: [bool; 2],
    chosen: usize,
}

#[derive(Clone, Copy, Debug, Default)]
struct Saved {
    cursor: Cursor,
    style: Style,
    charsets: Charsets,
    from_region: bool,
}

#[derive(Clone, Copy, Debug)]
struct Modes {
    wraps: bool,
    inserts: bool,
    /// Rows count from the top of the region that scrolls.
    from_region: bool,
    cursor_keys: bool,
    shows_cursor: bool,
    marks_pastes: bool,
}

impl Default for Modes {
    fn default() -> Self {
        Self {
            wraps: true,
            inserts: false,
            from_region: false,
            cursor_keys: false,
            shows_cursor: true,
            marks_pastes: false,
        }
    }
}

/// The screen of a command line, with everything that has scrolled away.
#[derive(Debug)]
pub struct Terminal {
    columns: usize,
    rows: usize,
    /// What has scrolled away, and then the rows of the screen.
    lines: VecDeque<Row>,
    /// How many lines are forgotten.
    gone: u64,
    /// The usual screen, while a program such as an editor has one of its own.
    usual: Option<(Vec<Row>, Cursor)>,
    cursor: Cursor,
    style: Style,
    charsets: Charsets,
    saved: Saved,
    /// The first and the last row that scroll.
    region: RangeInclusive<usize>,
    modes: Modes,
    tabs: Vec<bool>,
    last_letter: Option<char>,
    title: String,
    answers: String,
    parser: Parser,
}

fn usual_tabs(columns: usize) -> Vec<bool> {
    (0..columns).map(|column| column % TAB == 0).collect()
}

impl Terminal {
    pub fn new(size: Size) -> Self {
        let columns = usize::from(size.columns.max(SMALLEST.columns));
        let rows = usize::from(size.rows.max(SMALLEST.rows));
        Self {
            columns,
            rows,
            lines: (0..rows).map(|_| Row::blank(columns, Style::default())).collect(),
            gone: 0,
            usual: None,
            cursor: Cursor::default(),
            style: Style::default(),
            charsets: Charsets::default(),
            saved: Saved::default(),
            region: 0..=rows - 1,
            modes: Modes::default(),
            tabs: usual_tabs(columns),
            last_letter: None,
            title: String::new(),
            answers: String::new(),
            parser: Parser::default(),
        }
    }

    pub fn size(&self) -> Size {
        Size { columns: self.columns as u16, rows: self.rows as u16 }
    }

    /// Follows what programs have written. Some of it is a question, and what comes
    /// back is the answer to it, as if somebody had typed it.
    pub fn take_in(&mut self, output: &[u8]) -> String {
        let mut parser = std::mem::take(&mut self.parser);
        parser.take_in(output, |wish| self.follow(wish));
        self.parser = parser;
        std::mem::take(&mut self.answers)
    }

    /// What the program calls its window, if it says so.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The numbers of all lines there are.
    pub fn lines(&self) -> Range<u64> {
        self.gone..self.gone + self.lines.len() as u64
    }

    /// The number of the first line on the screen.
    pub fn top(&self) -> u64 {
        self.gone + self.start() as u64
    }

    /// Where the next letter goes, unless a program hides that.
    pub fn cursor(&self) -> Option<Place> {
        let line = self.top() + self.cursor.row as u64;
        let column = self.cursor.column as u16;
        self.modes.shows_cursor.then_some(Place { line, column })
    }

    /// What to send for a key.
    pub fn key(&self, key: Key<'_>, held: Held) -> String {
        keys::encode(key, held, self.modes.cursor_keys)
    }

    /// Whether the program tells pasted text from typed text. If it doesn't, every
    /// line that is pasted runs as soon as it arrives.
    pub fn marks_pastes(&self) -> bool {
        self.modes.marks_pastes
    }

    /// What to send for text that somebody pastes.
    pub fn paste(&self, text: &str) -> String {
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        // An instruction in it could end the paste early and run what follows.
        let is_fine = |letter: &char| !letter.is_control() || matches!(letter, '\r' | '\t');
        let text: String = text.chars().filter(is_fine).collect();
        if self.modes.marks_pastes { format!("\x1b[200~{text}\x1b[201~") } else { text }
    }

    /// A line, as pieces that each look the same.
    pub fn runs(&self, line: u64) -> Vec<Run> {
        let Some(row) = self.line(line) else { return Vec::new() };
        let mut runs: Vec<Run> = Vec::new();
        let mut before = Fit::Alone;
        for (column, cell) in row.cells[..row.used()].iter().enumerate() {
            if cell.letters.is_half() {
                if let Some(run) = runs.last_mut() {
                    run.columns += 1;
                }
                continue;
            }
            let text = cell.letters.as_str();
            let fit = Fit::of(text);
            let goes_on = fit != Fit::Alone && fit == before;
            match runs.last_mut() {
                Some(run) if goes_on && run.style == cell.style => {
                    run.columns += 1;
                    run.text.push_str(text);
                }
                _ => runs.push(Run {
                    column: column as u16,
                    columns: 1,
                    text: text.to_owned(),
                    style: cell.style,
                }),
            }
            before = fit;
        }
        runs
    }

    /// The text from one place up to, but without, another.
    pub fn text(&self, from: Place, to: Place) -> String {
        let mut text = String::new();
        let all = self.lines();
        for number in from.line.max(all.start)..(to.line + 1).min(all.end) {
            let Some(row) = self.line(number) else { break };
            let start = if number == from.line { usize::from(from.column) } else { 0 };
            let is_last = number == to.line;
            let end = if is_last { usize::from(to.column) } else { usize::MAX };
            let end = end.min(row.used());
            let before = text.len();
            for cell in row.cells.get(start.min(end)..end).unwrap_or_default() {
                text.push_str(cell.letters.as_str());
            }
            if !is_last && !row.goes_on {
                text.truncate(before + text[before..].trim_end().len());
                text.push('\n');
            }
        }
        text
    }

    /// The word at a place, or a path or address: from its first letter up to the
    /// place after its last one.
    pub fn word_at(&self, place: Place) -> (Place, Place) {
        let is_word = |cell: &Cell| {
            let letter = cell.letters.as_str().chars().next();
            letter.is_none_or(|letter| {
                letter.is_alphanumeric() || r"_-.,:~$@%+=&?#\/*".contains(letter)
            })
        };
        let at = usize::from(place.column);
        let cells = self.line(place.line).map(|row| row.cells.as_slice()).unwrap_or_default();
        if !cells.get(at).is_some_and(is_word) {
            return (place, Place { column: place.column.saturating_add(1), ..place });
        }
        let before = cells[..at].iter().rev().take_while(|cell| is_word(cell)).count();
        let after = cells[at..].iter().take_while(|cell| is_word(cell)).count();
        let place = |column: usize| Place { column: column as u16, ..place };
        (place(at - before), place(at + after))
    }

    /// Makes room for more or fewer letters. Windows does the same with its own copy
    /// and writes again what has moved.
    pub fn resize(&mut self, size: Size) {
        let columns = usize::from(size.columns.max(SMALLEST.columns));
        let rows = usize::from(size.rows.max(SMALLEST.rows));
        if (columns, rows) == (self.columns, self.rows) {
            return;
        }
        let start = self.start();
        self.columns = columns;
        for row in self.lines.range_mut(start..) {
            row.fit(columns);
        }
        while self.rows > rows {
            // Blank rows at the bottom go first, and then the oldest text.
            let is_spare =
                self.cursor.row + 1 < self.rows && self.lines.back().is_some_and(Row::is_blank);
            if is_spare {
                self.lines.pop_back();
            } else {
                self.cursor.row = self.cursor.row.saturating_sub(1);
                if self.usual.is_some() {
                    self.lines.remove(start);
                }
            }
            self.rows -= 1;
        }
        while self.rows < rows {
            self.lines.push_back(Row::blank(columns, Style::default()));
            self.rows += 1;
        }
        self.region = 0..=rows - 1;
        self.tabs = usual_tabs(columns);
        self.cursor.column = self.cursor.column.min(columns - 1);
        self.cursor.is_full = false;
        self.saved.cursor.row = self.saved.cursor.row.min(rows - 1);
        self.saved.cursor.column = self.saved.cursor.column.min(columns - 1);
        self.forget_oldest();
    }

    // ---- The rows

    /// Where the screen begins in the list of lines.
    fn start(&self) -> usize {
        self.lines.len() - self.rows
    }

    fn line(&self, number: u64) -> Option<&Row> {
        self.lines.get(usize::try_from(number.checked_sub(self.gone)?).ok()?)
    }

    fn row(&mut self, row: usize) -> &mut Row {
        let at = self.start() + row.min(self.rows - 1);
        &mut self.lines[at]
    }

    fn forget_oldest(&mut self) {
        while self.start() > MOST_LINES {
            self.lines.pop_front();
            self.gone += 1;
        }
    }

    /// Moves the region up by one row, with a blank one at its bottom.
    fn scroll_up(&mut self) {
        let (start, blank) = (self.start(), Row::blank(self.columns, self.style));
        let (top, bottom) = (*self.region.start(), *self.region.end());
        if top == 0 && self.usual.is_none() {
            // The row at the top stays readable: it is now the last one above.
            self.lines.insert(start + bottom + 1, blank);
            if let Some(row) = self.lines.get_mut(start) {
                let used = row.used();
                row.cells.truncate(used);
                row.cells.shrink_to_fit();
            }
            self.forget_oldest();
        } else {
            self.lines.remove(start + top);
            self.lines.insert(start + bottom, blank);
        }
    }

    fn scroll_down(&mut self) {
        let (start, blank) = (self.start(), Row::blank(self.columns, self.style));
        self.lines.remove(start + *self.region.end());
        self.lines.insert(start + *self.region.start(), blank);
    }

    /// Does something to the region from the cursor's row on, as if it began there.
    fn below_cursor(&mut self, count: usize, change: impl Fn(&mut Self)) {
        if !self.region.contains(&self.cursor.row) {
            return;
        }
        let whole = self.region.clone();
        // Only a region that begins at the very top keeps what it moves out.
        let usual = self.usual.take();
        let is_top = self.cursor.row == 0 && usual.is_none();
        self.usual = if is_top { Some((Vec::new(), Cursor::default())) } else { usual };
        self.region = self.cursor.row..=*whole.end();
        for _ in 0..count.min(self.rows) {
            change(self);
        }
        self.region = whole;
        if is_top {
            self.usual = None;
        }
        self.cursor.column = 0;
        self.cursor.is_full = false;
    }

    fn erase(&mut self, row: usize, columns: Range<usize>) {
        let blank = Cell::blank(self.style);
        let all = self.columns;
        let cells = &mut self.row(row).cells;
        let (from, to) = (columns.start.min(all), columns.end.min(all));
        // Half of a wide letter doesn't stay behind.
        if cells.get(from).is_some_and(|cell| cell.letters.is_half()) && from > 0 {
            cells[from - 1] = blank;
        }
        if cells.get(to).is_some_and(|cell| cell.letters.is_half()) {
            cells[to] = blank;
        }
        cells[from..to].fill(blank);
        if to == all {
            self.row(row).goes_on = false;
        }
    }

    // ---- What programs want

    fn follow(&mut self, wish: Wish) {
        match wish {
            Wish::Letter(letter) => self.put(letter),
            Wish::Control(code) => self.control(code),
            Wish::Escape { between, last } => self.escape(between, last),
            Wish::Order(order) => self.order(&order),
            Wish::Text { number: 0 | 2, text } => {
                self.title = text
                    .chars()
                    .filter(|letter| !letter.is_control())
                    .take(LONGEST_TITLE)
                    .collect();
            }
            // Others would change colours, open links or fill the clipboard.
            Wish::Text { .. } => {}
        }
    }

    fn put(&mut self, letter: char) {
        let letter = if self.charsets.draws[self.charsets.chosen] { drawn(letter) } else { letter };
        let width = UnicodeWidthChar::width(letter).unwrap_or(0);
        if width == 0 {
            return self.add_mark(letter);
        }
        let fits = self.cursor.column + width <= self.columns;
        if self.modes.wraps && (self.cursor.is_full || !fits) {
            self.row(self.cursor.row).goes_on = true;
            self.cursor.column = 0;
            self.line_feed();
        }
        let column = self.cursor.column.min(self.columns - width);
        self.cursor.is_full = false;
        if self.modes.inserts {
            self.insert(width);
        }
        self.erase(self.cursor.row, column..column + width);
        let style = self.style;
        let cells = &mut self.row(self.cursor.row).cells;
        cells[column] = Cell { letters: letter.into(), style };
        if width == 2 {
            cells[column + 1] = Cell { letters: Letters::HALF, style };
        }
        self.last_letter = Some(letter);
        self.cursor.column = column + width;
        if self.cursor.column >= self.columns {
            self.cursor.column = self.columns - 1;
            self.cursor.is_full = true;
        }
    }

    /// Puts a mark, such as an accent, on the letter before it.
    fn add_mark(&mut self, mark: char) {
        let Cursor { row, column, is_full } = self.cursor;
        let Some(mut at) = (if is_full { Some(column) } else { column.checked_sub(1) }) else {
            return;
        };
        let cells = &mut self.row(row).cells;
        if cells[at].letters.is_half() {
            at = at.saturating_sub(1);
        }
        cells[at].letters.push(mark);
    }

    fn line_feed(&mut self) {
        if self.cursor.row == *self.region.end() {
            self.scroll_up();
        } else if self.cursor.row + 1 < self.rows {
            self.cursor.row += 1;
        }
        self.cursor.is_full = false;
    }

    fn reverse_line_feed(&mut self) {
        if self.cursor.row == *self.region.start() {
            self.scroll_down();
        } else {
            self.cursor.row = self.cursor.row.saturating_sub(1);
        }
        self.cursor.is_full = false;
    }

    fn control(&mut self, code: u8) {
        match code {
            0x08 => self.move_to(self.cursor.row, self.cursor.column.saturating_sub(1)),
            0x09 => self.tab(1),
            0x0A..=0x0C => self.line_feed(),
            0x0D => self.move_to(self.cursor.row, 0),
            0x0E => self.charsets.chosen = 1,
            0x0F => self.charsets.chosen = 0,
            _ => {}
        }
    }

    fn escape(&mut self, between: Option<u8>, last: u8) {
        match (between, last) {
            (None, b'7') => self.save(),
            (None, b'8') => self.restore(),
            (None, b'D') => self.line_feed(),
            (None, b'E') => {
                self.cursor.column = 0;
                self.line_feed();
            }
            (None, b'M') => self.reverse_line_feed(),
            (None, b'H') => self.tabs[self.cursor.column] = true,
            (None, b'c') => {
                let mut fresh = Self::new(self.size());
                std::mem::swap(&mut fresh.answers, &mut self.answers);
                fresh.gone = self.gone + self.lines.len() as u64;
                *self = fresh;
            }
            (Some(b'('), set) => self.charsets.draws[0] = set == b'0',
            (Some(b')'), set) => self.charsets.draws[1] = set == b'0',
            _ => {}
        }
    }

    fn save(&mut self) {
        self.saved = Saved {
            cursor: self.cursor,
            style: self.style,
            charsets: self.charsets,
            from_region: self.modes.from_region,
        };
    }

    fn restore(&mut self) {
        let Saved { cursor, style, charsets, from_region } = self.saved;
        (self.cursor, self.style, self.charsets) = (cursor, style, charsets);
        self.modes.from_region = from_region;
    }

    fn move_to(&mut self, row: usize, column: usize) {
        self.cursor = Cursor {
            row: row.min(self.rows - 1),
            column: column.min(self.columns - 1),
            is_full: false,
        };
    }

    /// Up and down stop at the edge of the region, unless they start beyond it.
    fn move_by(&mut self, count: usize, down: bool) {
        let (top, bottom) = (*self.region.start(), *self.region.end());
        let row = self.cursor.row;
        let row = if down {
            let edge = if row <= bottom { bottom } else { self.rows - 1 };
            (row + count).min(edge)
        } else {
            let edge = if row >= top { top } else { 0 };
            row.saturating_sub(count).max(edge)
        };
        self.move_to(row, self.cursor.column);
    }

    fn tab(&mut self, count: usize) {
        let mut column = self.cursor.column;
        for _ in 0..count.min(self.columns) {
            let next = (column + 1..self.columns).find(|column| self.tabs[*column]);
            column = next.unwrap_or(self.columns - 1);
        }
        self.move_to(self.cursor.row, column);
    }

    fn tab_back(&mut self, count: usize) {
        let mut column = self.cursor.column;
        for _ in 0..count.min(self.columns) {
            column = (0..column).rev().find(|column| self.tabs[*column]).unwrap_or(0);
        }
        self.move_to(self.cursor.row, column);
    }

    /// Makes room at the cursor. What is pushed out of the line is gone.
    fn insert(&mut self, count: usize) {
        let (column, blank) = (self.cursor.column, Cell::blank(self.style));
        let count = count.min(self.columns - column);
        let cells = &mut self.row(self.cursor.row).cells;
        cells[column..].rotate_right(count);
        cells[column..column + count].fill(blank);
        self.cursor.is_full = false;
    }

    fn delete(&mut self, count: usize) {
        let (column, blank) = (self.cursor.column, Cell::blank(self.style));
        let count = count.min(self.columns - column);
        let columns = self.columns;
        let cells = &mut self.row(self.cursor.row).cells;
        cells[column..].rotate_left(count);
        cells[columns - count..].fill(blank);
        self.cursor.is_full = false;
    }

    fn order(&mut self, order: &Order) {
        let Cursor { row, column, .. } = self.cursor;
        let count = order.count(0);
        match (order.sign, order.between, order.last) {
            (None, None, b'@') => self.insert(count),
            (None, None, b'A') => self.move_by(count, false),
            (None, None, b'B' | b'e') => self.move_by(count, true),
            (None, None, b'C' | b'a') => self.move_to(row, column.saturating_add(count)),
            (None, None, b'D') => self.move_to(row, column.saturating_sub(count)),
            (None, None, b'E' | b'F') => {
                self.move_by(count, order.last == b'E');
                self.cursor.column = 0;
            }
            (None, None, b'G' | b'`') => self.move_to(row, count - 1),
            (None, None, b'H' | b'f') => {
                self.move_to_row(count - 1);
                self.move_to(self.cursor.row, order.count(1) - 1);
            }
            (None, None, b'd') => self.move_to_row(count - 1),
            (None, None, b'I') => self.tab(count),
            (None, None, b'Z') => self.tab_back(count),
            (None | Some(b'?'), None, b'J') => self.erase_screen(order.number(0)),
            (None | Some(b'?'), None, b'K') => match order.number(0) {
                0 => self.erase(row, column..self.columns),
                1 => self.erase(row, 0..column + 1),
                2 => self.erase(row, 0..self.columns),
                _ => {}
            },
            (None, None, b'L') => self.below_cursor(count, Self::scroll_down),
            (None, None, b'M') => self.below_cursor(count, Self::scroll_up),
            (None, None, b'P') => self.delete(count),
            (None, None, b'X') => self.erase(row, column..column.saturating_add(count)),
            (None, None, b'S') => (0..count.min(self.rows)).for_each(|_| self.scroll_up()),
            (None, None, b'T') => (0..count.min(self.rows)).for_each(|_| self.scroll_down()),
            (None, None, b'b') => {
                if let Some(letter) = self.last_letter {
                    let most = self.columns * self.rows;
                    (0..count.min(most)).for_each(|_| self.put(letter));
                }
            }
            (None, None, b'g') => match order.number(0) {
                0 => self.tabs[column] = false,
                3 => self.tabs.fill(false),
                _ => {}
            },
            (None, None, b'm') => self.restyle(&order.numbers),
            (None, None, b'r') => {
                let bottom = match order.number(1) {
                    0 => self.rows,
                    bottom => usize::from(bottom).min(self.rows),
                };
                if count < bottom {
                    self.region = count - 1..=bottom - 1;
                    self.move_to_row(0);
                    self.cursor.column = 0;
                }
            }
            (None, None, b's') => self.save(),
            (None, None, b'u') => self.restore(),
            (None, None, b'n') => match order.number(0) {
                5 => self.answers.push_str("\x1b[0n"),
                6 => {
                    let top = if self.modes.from_region { *self.region.start() } else { 0 };
                    let row = row.saturating_sub(top) + 1;
                    self.answers.push_str(&format!("\x1b[{row};{}R", column + 1));
                }
                _ => {}
            },
            // "What are you?" A simple terminal with colours.
            (None, None, b'c') if order.number(0) == 0 => self.answers.push_str("\x1b[?62;22c"),
            (Some(b'>'), None, b'c') if order.number(0) == 0 => {
                self.answers.push_str("\x1b[>0;10;1c");
            }
            (None, None, b't') if order.number(0) == 18 => {
                self.answers.push_str(&format!("\x1b[8;{};{}t", self.rows, self.columns));
            }
            (Some(b'?'), Some(b'$'), b'p') => {
                self.answers.push_str(&format!("\x1b[?{};0$y", order.number(0)));
            }
            (None, Some(b'!'), b'p') => {
                self.modes = Modes::default();
                (self.style, self.charsets) = (Style::default(), Charsets::default());
                self.region = 0..=self.rows - 1;
                self.saved = Saved::default();
            }
            (sign, None, last @ (b'h' | b'l')) => {
                for number in &order.numbers {
                    self.switch(sign, number.value, last == b'h');
                }
            }
            _ => {}
        }
    }

    fn move_to_row(&mut self, row: usize) {
        let column = self.cursor.column;
        if self.modes.from_region {
            let row = row.saturating_add(*self.region.start()).min(*self.region.end());
            self.move_to(row, column);
        } else {
            self.move_to(row, column);
        }
    }

    fn erase_screen(&mut self, what: u16) {
        let Cursor { row, column, .. } = self.cursor;
        let (rows, columns) = (self.rows, self.columns);
        match what {
            0 => {
                self.erase(row, column..columns);
                (row + 1..rows).for_each(|row| self.erase(row, 0..columns));
            }
            1 => {
                (0..row).for_each(|row| self.erase(row, 0..columns));
                self.erase(row, 0..column + 1);
            }
            2 => (0..rows).for_each(|row| self.erase(row, 0..columns)),
            // Everything that has scrolled away.
            3 => {
                let above = self.start();
                self.lines.drain(..above);
                self.gone += above as u64;
            }
            _ => {}
        }
    }

    fn switch(&mut self, sign: Option<u8>, mode: u16, on: bool) {
        match (sign, mode) {
            (None, 4) => self.modes.inserts = on,
            (Some(b'?'), 1) => self.modes.cursor_keys = on,
            (Some(b'?'), 6) => {
                self.modes.from_region = on;
                self.move_to_row(0);
                self.cursor.column = 0;
            }
            (Some(b'?'), 7) => self.modes.wraps = on,
            (Some(b'?'), 25) => self.modes.shows_cursor = on,
            (Some(b'?'), 47 | 1047) => self.use_own_screen(on),
            (Some(b'?'), 1048) if on => self.save(),
            (Some(b'?'), 1048) => self.restore(),
            (Some(b'?'), 1049) => {
                if on {
                    self.save();
                }
                self.use_own_screen(on);
                if !on {
                    self.restore();
                }
            }
            (Some(b'?'), 2004) => self.modes.marks_pastes = on,
            _ => {}
        }
    }

    /// Gives a program such as an editor a screen of its own, or takes it away again.
    /// The usual one comes back as it was.
    fn use_own_screen(&mut self, own: bool) {
        let start = self.start();
        if own && self.usual.is_none() {
            let usual: Vec<Row> = self.lines.drain(start..).collect();
            self.usual = Some((usual, self.cursor));
            let blank = || Row::blank(self.columns, Style::default());
            self.lines.extend((0..self.rows).map(|_| blank()));
        } else if !own && let Some((usual, cursor)) = self.usual.take() {
            self.lines.truncate(start);
            let before = usual.len();
            self.lines.extend(usual);
            // The window may have changed its size in the meantime.
            let after = std::mem::replace(&mut self.rows, before);
            self.cursor = cursor;
            let columns = self.columns;
            for row in self.lines.range_mut(start..) {
                row.fit(columns);
            }
            let rows = u16::try_from(after).unwrap_or(u16::MAX);
            self.resize(Size { columns: columns as u16, rows });
            self.move_to(self.cursor.row, self.cursor.column);
        }
        self.region = 0..=self.rows - 1;
    }

    /// Colours and the like, for everything that comes from here on.
    fn restyle(&mut self, numbers: &[Number]) {
        if numbers.is_empty() {
            self.style = Style::default();
        }
        let mut at = 0;
        while let Some(number) = numbers.get(at) {
            let details = numbers[at + 1..].iter().take_while(|number| number.is_detail).count();
            let style = &mut self.style;
            let mut used = 1 + details;
            match number.value {
                0 => *style = Style::default(),
                1 => style.bold = true,
                2 => style.faint = true,
                3 => style.italic = true,
                // `4:0` means none. The other details are kinds of lines.
                4 => style.underlined = details == 0 || numbers[at + 1].value != 0,
                7 => style.swapped = true,
                8 => style.hidden = true,
                9 => style.struck = true,
                21 => style.underlined = true,
                22 => (style.bold, style.faint) = (false, false),
                23 => style.italic = false,
                24 => style.underlined = false,
                27 => style.swapped = false,
                28 => style.hidden = false,
                29 => style.struck = false,
                code @ 30..=37 => style.ink = Colour::Numbered(code as u8 - 30),
                code @ 40..=47 => style.paper = Colour::Numbered(code as u8 - 40),
                code @ 90..=97 => style.ink = Colour::Numbered(code as u8 - 90 + 8),
                code @ 100..=107 => style.paper = Colour::Numbered(code as u8 - 100 + 8),
                39 => style.ink = Colour::Usual,
                49 => style.paper = Colour::Usual,
                code @ (38 | 48) => {
                    let (colour, length) = colour(&numbers[at + 1..], details > 0);
                    used = 1 + length.max(details);
                    if let Some(colour) = colour {
                        let place = if code == 38 { &mut style.ink } else { &mut style.paper };
                        *place = colour;
                    }
                }
                _ => {}
            }
            at += used;
        }
    }
}

/// Reads `5;number` or `2;red;green;blue`, and says how many numbers that took. As
/// details there may be one more, for the kind of colour space.
fn colour(numbers: &[Number], as_details: bool) -> (Option<Colour>, usize) {
    let value = |at: usize| numbers.get(at).map(|number: &Number| number.value);
    let part = |at: usize| value(at).map(|value| value.min(255) as u8);
    match value(0) {
        Some(5) => (part(1).map(Colour::Numbered), 2),
        Some(2) => {
            let details = numbers.iter().take_while(|number| number.is_detail).count();
            let from = if as_details && details >= 5 { 2 } else { 1 };
            let exact = part(from).zip(part(from + 1)).zip(part(from + 2));
            (exact.map(|((red, green), blue)| Colour::Exact([red, green, blue])), from + 3)
        }
        _ => (None, 0),
    }
}

/// The lines and corners that some programs draw with letters.
fn drawn(letter: char) -> char {
    match letter {
        '`' => '◆',
        'a' => '▒',
        'f' => '°',
        'g' => '±',
        'j' => '┘',
        'k' => '┐',
        'l' => '┌',
        'm' => '└',
        'n' => '┼',
        'q' => '─',
        't' => '├',
        'u' => '┤',
        'v' => '┴',
        'w' => '┬',
        'x' => '│',
        '~' => '·',
        other => other,
    }
}

#[cfg(test)]
#[path = "screen_tests.rs"]
mod tests;
