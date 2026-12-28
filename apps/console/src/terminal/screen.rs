//! Which part of a command line is in view, and which part the teacher has marked.

use std::ops::Range;

use rw_terminal::{Place, Run, Size, Terminal};

/// A line as it is in view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub runs: Vec<Run>,
    /// The columns that are marked.
    pub marked: Range<u16>,
}

#[derive(Debug)]
pub struct Screen {
    pub terminal: Terminal,
    /// The first line in view. `None` keeps the end in view.
    top: Option<u64>,
    /// Where the mark was begun, and its other end, which may be before that.
    mark: Option<(Place, Place)>,
    /// The end was in view before the mark. New output would carry it off while it is
    /// being made, so the view stands still until the mark has gone.
    held_still: bool,
    /// Parts of a line that the wheel has been turned.
    rest: f32,
}

impl Screen {
    pub fn new(size: Size) -> Self {
        let terminal = Terminal::new(size);
        Self { terminal, top: None, mark: None, held_still: false, rest: 0.0 }
    }

    fn rows(&self) -> u64 {
        self.terminal.size().rows.into()
    }

    // ---- What is in view

    fn first(&self) -> u64 {
        let (start, end) = (self.terminal.lines().start, self.terminal.top());
        self.top.map_or(end, |top| top.clamp(start, end))
    }

    fn go_to(&mut self, line: u64) {
        let line = line.max(self.terminal.lines().start);
        self.top = (line < self.terminal.top()).then_some(line);
        self.held_still = false;
    }

    /// The end is in view and nothing is marked.
    pub fn is_at_end(&self) -> bool {
        self.top.is_none() && self.mark.is_none()
    }

    /// Keeps the end in view from now on.
    pub fn go_to_end(&mut self) {
        self.go_to(u64::MAX);
    }

    /// So many lines down, or up if there are fewer than 0 of them.
    pub fn move_lines(&mut self, lines: i64) {
        if lines != 0 {
            self.go_to(self.first().saturating_add_signed(lines));
        }
    }

    pub fn move_pages(&mut self, pages: i64) {
        // One line stays in view, to find one's place again.
        self.move_lines(pages * (self.rows() as i64 - 1).max(1));
    }

    /// The same for a wheel or touchpad, which also turn by parts of a line.
    pub fn scroll(&mut self, lines: f32) {
        self.rest += lines;
        let whole = self.rest.trunc();
        self.rest -= whole;
        self.move_lines(whole as i64);
    }

    /// From 0 for the very first line to 1 for the end.
    pub fn scroll_to(&mut self, place: f32) {
        let start = self.terminal.lines().start;
        let hidden = (self.terminal.top() - start) as f32;
        self.go_to(start + (hidden * place.clamp(0.0, 1.0)).round() as u64);
    }

    /// How much of everything is in view, and how far down that is. Both are from 0
    /// to 1.
    pub fn bar(&self) -> (f32, f32) {
        let start = self.terminal.lines().start;
        let hidden = (self.terminal.top() - start) as f32;
        let rows = self.rows() as f32;
        let place = if hidden > 0.0 { (self.first() - start) as f32 / hidden } else { 0.0 };
        (rows / (rows + hidden), place)
    }

    pub fn lines(&self) -> Vec<Line> {
        let first = self.first();
        let numbers = first..first + self.rows();
        numbers
            .map(|line| Line { runs: self.terminal.runs(line), marked: self.marked_in(line) })
            .collect()
    }

    /// Everything in view, for someone who has it read out.
    pub fn text(&self) -> String {
        let start = Place { line: self.first(), column: 0 };
        let end = Place { line: start.line + self.rows(), column: 0 };
        self.terminal.text(start, end).trim_end().to_owned()
    }

    /// The row and column where the next letter goes, if they are in view.
    pub fn cursor(&self) -> Option<(u16, u16)> {
        let place = self.terminal.cursor()?;
        let row = place.line.checked_sub(self.first()).filter(|row| *row < self.rows())?;
        Some((row as u16, place.column))
    }

    // ---- What is marked

    /// The place that is so many letters and lines from the top left corner.
    fn place(&self, column: f32, row: f32) -> Place {
        let size = self.terminal.size();
        let row = row.clamp(0.0, f32::from(size.rows - 1)) as u64;
        Place {
            line: self.first() + row,
            column: column.clamp(0.0, f32::from(size.columns)) as u16,
        }
    }

    /// Begins a mark, or makes the one that is there larger or smaller.
    pub fn begin_mark(&mut self, column: f32, row: f32, further: bool) {
        let place = self.place(column.round(), row);
        match &mut self.mark {
            Some((_, end)) if further => *end = place,
            _ => {
                self.forget_mark();
                self.mark = Some((place, place));
            }
        }
        self.hold_still();
    }

    pub fn mark_to(&mut self, column: f32, row: f32) {
        // Beyond the edge, what comes next moves into view.
        let rows = f32::from(self.terminal.size().rows);
        if row < 0.0 {
            self.move_lines(row.floor() as i64);
        } else if row >= rows {
            self.move_lines((row - rows).floor() as i64 + 1);
        }
        let place = self.place(column.round(), row);
        if let Some((_, end)) = &mut self.mark {
            *end = place;
        }
        self.hold_still();
    }

    pub fn mark_word(&mut self, column: f32, row: f32) {
        self.mark = Some(self.terminal.word_at(self.place(column.floor(), row)));
        self.hold_still();
    }

    pub fn mark_all(&mut self) {
        let lines = self.terminal.lines();
        let end = Place { line: lines.end, column: 0 };
        self.mark = Some((Place { line: lines.start, column: 0 }, end));
        self.hold_still();
    }

    fn hold_still(&mut self) {
        if self.top.is_none() && self.has_mark() {
            self.top = Some(self.first());
            self.held_still = true;
        }
    }

    pub fn forget_mark(&mut self) {
        self.mark = None;
        if self.held_still {
            self.go_to_end();
        }
    }

    /// The first place that is marked, and the one after the last.
    fn marked(&self) -> Option<(Place, Place)> {
        let (one, other) = self.mark?;
        (one != other).then(|| (one.min(other), one.max(other)))
    }

    pub fn has_mark(&self) -> bool {
        self.marked().is_some()
    }

    /// The marked text, without the empty space after it.
    pub fn marked_text(&self) -> String {
        let marked = self.marked().map(|(from, to)| self.terminal.text(from, to));
        marked.unwrap_or_default().trim_end().to_owned()
    }

    fn marked_in(&self, line: u64) -> Range<u16> {
        let Some((from, to)) = self.marked() else { return 0..0 };
        if !(from.line..=to.line).contains(&line) {
            return 0..0;
        }
        let start = if line == from.line { from.column } else { 0 };
        let end = if line == to.line { to.column } else { self.terminal.size().columns };
        start..end.max(start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ten letters wide and four lines high, after so many numbered lines.
    fn screen(lines: u32) -> Screen {
        let mut screen = Screen::new(Size { columns: 10, rows: 4 });
        write(&mut screen, 1..=lines);
        screen
    }

    fn write(screen: &mut Screen, numbers: impl Iterator<Item = u32>) {
        for number in numbers {
            screen.terminal.take_in(format!("line {number}\r\n").as_bytes());
        }
    }

    fn seen(screen: &Screen) -> Vec<String> {
        let text = |line: &Line| line.runs.iter().map(|run| run.text.as_str()).collect();
        screen.lines().iter().map(text).collect()
    }

    #[test]
    fn the_end_stays_in_view_until_someone_scrolls_up() {
        let mut screen = screen(2);
        assert_eq!(seen(&screen), ["line 1", "line 2", "", ""]);
        assert_eq!((screen.bar(), screen.cursor()), ((1.0, 0.0), Some((2, 0))));
        write(&mut screen, 3..=8);
        assert_eq!(seen(&screen), ["line 6", "line 7", "line 8", ""]);
        assert_eq!(screen.bar(), (4.0 / 9.0, 1.0));

        screen.scroll(-3.0);
        assert_eq!(seen(&screen), ["line 3", "line 4", "line 5", "line 6"]);
        assert_eq!(screen.cursor(), None);
        write(&mut screen, 9..=10);
        assert_eq!(seen(&screen)[0], "line 3");
        assert_eq!(screen.text(), "line 3\nline 4\nline 5\nline 6");

        screen.scroll(3.0);
        assert_eq!(seen(&screen)[0], "line 6");
        assert!(!screen.is_at_end());
        // The last page follows the end again.
        screen.scroll(100.0);
        assert!(screen.is_at_end());
        write(&mut screen, 11..=11);
        assert_eq!(seen(&screen)[0], "line 9");
    }

    #[test]
    fn a_touchpad_scrolls_in_parts_of_a_line() {
        let mut screen = screen(20);
        let before = screen.first();
        (0..4).for_each(|_| screen.scroll(-0.3));
        assert_eq!(screen.first(), before - 1);
        screen.scroll(-1000.0);
        assert_eq!(seen(&screen)[0], "line 1");
        screen.move_pages(1);
        assert_eq!(seen(&screen)[0], "line 4");
        screen.scroll_to(0.5);
        assert_eq!(seen(&screen)[0], "line 10");
        assert_eq!(screen.bar().1, 9.0 / 17.0);
        screen.scroll_to(1.0);
        assert_eq!(screen.top, None);
    }

    #[test]
    fn marks_go_from_letter_to_letter_and_over_lines() {
        let mut screen = screen(3);
        screen.begin_mark(4.6, 0.5, false);
        assert!(!screen.has_mark());
        screen.mark_to(5.9, 0.5);
        assert_eq!(screen.marked_text(), "1");
        screen.mark_to(4.2, 2.0);
        assert_eq!(screen.marked_text(), "1\nline 2\nline");
        let marked: Vec<_> = screen.lines().into_iter().map(|line| line.marked).collect();
        assert_eq!(marked, [5..10, 0..10, 0..4, 0..0]);

        // Backwards, and with Shift from where it was begun.
        screen.begin_mark(0.0, 0.0, true);
        assert_eq!(screen.marked_text(), "line");
        screen.mark_word(1.7, 1.2);
        assert_eq!(screen.marked_text(), "line");
        assert_eq!(screen.lines()[1].marked, 0..4);
        screen.mark_all();
        assert_eq!(screen.marked_text(), "line 1\nline 2\nline 3");
        screen.forget_mark();
        assert_eq!((screen.has_mark(), screen.marked_text()), (false, String::new()));
    }

    #[test]
    fn what_is_being_marked_stands_still() {
        let mut screen = screen(8);
        screen.begin_mark(0.0, 1.0, false);
        write(&mut screen, 9..=9);
        assert_eq!(seen(&screen)[0], "line 7");
        screen.mark_to(6.0, 1.0);
        write(&mut screen, 10..=12);
        assert_eq!(seen(&screen)[0], "line 7");
        assert_eq!(screen.marked_text(), "line 7\nline 8");
        screen.forget_mark();
        assert_eq!(seen(&screen)[0], "line 10");

        // Who has scrolled up stays there.
        screen.scroll(-2.0);
        screen.mark_word(0.0, 0.0);
        screen.forget_mark();
        assert_eq!(seen(&screen)[0], "line 8");
    }

    #[test]
    fn marking_beyond_the_edge_goes_on() {
        let mut screen = screen(8);
        screen.begin_mark(6.0, 1.0, false);
        screen.mark_to(0.0, -1.5);
        assert_eq!(seen(&screen)[0], "line 4");
        assert_eq!(screen.marked_text(), "line 4\nline 5\nline 6\nline 7");
        screen.mark_to(6.0, 4.2);
        assert_eq!(seen(&screen)[0], "line 5");
    }
}
