use proptest::prelude::*;

use super::*;

fn terminal(columns: u16, rows: u16, output: &str) -> Terminal {
    let mut terminal = Terminal::new(Size { columns, rows });
    terminal.take_in(output.as_bytes());
    terminal
}

/// All lines, without the blanks at their ends.
fn all(terminal: &Terminal) -> Vec<String> {
    let line = |line| {
        let next = Place { line, column: u16::MAX };
        terminal.text(Place { line, column: 0 }, next).trim_end().to_owned()
    };
    terminal.lines().map(line).collect()
}

/// The lines on the screen.
fn shown(terminal: &Terminal) -> Vec<String> {
    all(terminal).split_off((terminal.top() - terminal.lines().start) as usize)
}

fn cursor(terminal: &Terminal) -> (u64, u16) {
    let place = terminal.cursor().expect("the cursor is hidden");
    (place.line - terminal.top(), place.column)
}

#[test]
fn text_fills_lines_and_scrolls() {
    let terminal = terminal(5, 3, "one\r\ntwo\r\nthree four\r\nfive");
    assert_eq!(shown(&terminal), ["three", " four", "five"]);
    assert_eq!(all(&terminal), ["one", "two", "three", " four", "five"]);
    assert_eq!(terminal.lines(), 0..5);
    assert_eq!(cursor(&terminal), (2, 4));
}

#[test]
fn a_full_line_waits_for_the_next_letter() {
    let mut terminal = terminal(3, 2, "abc");
    assert_eq!(cursor(&terminal), (0, 2));
    terminal.take_in(b"\r\nd");
    assert_eq!(shown(&terminal), ["abc", "d"], "no blank line in between");
    // Without wrapping, the last letter is replaced again and again.
    terminal.take_in(b"\x1b[?7l\x1b[1;1Hvwxyz");
    assert_eq!(shown(&terminal), ["vwz", "d"]);
}

#[test]
fn copied_text_has_its_own_line_breaks_only() {
    let terminal = terminal(5, 3, "abcdefgh\r\nij   \r\nkl");
    let (from, to) = (Place { line: 0, column: 1 }, Place { line: 3, column: 1 });
    assert_eq!(terminal.text(from, to), "bcdefgh\nij\nk");
    assert_eq!(terminal.text(from, Place { line: 0, column: 3 }), "bc");
    assert_eq!(terminal.text(to, from), "");
    let beyond = Place { line: 90, column: 90 };
    assert_eq!(terminal.text(from, beyond), "bcdefgh\nij\nkl\n");
}

#[test]
fn programs_move_and_erase() {
    let mut terminal = terminal(6, 3, "aaaaaa\r\nbbbbbb\r\ncccccc");
    terminal.take_in(b"\x1b[2;3H\x1b[K");
    assert_eq!(shown(&terminal), ["aaaaaa", "bb", "cccccc"]);
    terminal.take_in(b"\x1b[1;4H\x1b[1K");
    assert_eq!(shown(&terminal), ["    aa", "bb", "cccccc"]);
    terminal.take_in(b"\x1b[3;1H\x1b[2X\x1b[A\x1b[2Cx");
    assert_eq!(shown(&terminal), ["    aa", "bbx", "  cccc"]);
    terminal.take_in(b"\x1b[3;3H\x1b[2P\x1b[1;1H\x1b[2@hi");
    assert_eq!(shown(&terminal), ["hi    ".trim_end(), "bbx", "  cc"]);
    terminal.take_in(b"\x1b[2;2H\x1b[J");
    assert_eq!(shown(&terminal), ["hi", "b", ""]);
    terminal.take_in(b"\x1b[2J");
    assert_eq!(shown(&terminal), ["", "", ""]);
    assert_eq!(cursor(&terminal), (1, 1));
    terminal.take_in(b"\x1b[99;99H");
    assert_eq!(cursor(&terminal), (2, 5));
}

#[test]
fn only_a_part_of_the_screen_scrolls() {
    let mut terminal = terminal(3, 4, "a\r\nb\r\nc\r\nd");
    terminal.take_in(b"\x1b[2;3r\x1b[3;1H\n");
    assert_eq!(shown(&terminal), ["a", "c", "", "d"]);
    assert_eq!(all(&terminal).len(), 4, "nothing was kept from the middle");
    terminal.take_in(b"\x1b[2;1H\x1bM");
    assert_eq!(shown(&terminal), ["a", "", "c", "d"]);
    terminal.take_in(b"\x1b[r\x1b[1;1H\x1b[2M");
    assert_eq!(shown(&terminal), ["c", "d", "", ""]);
    assert_eq!(all(&terminal).len(), 4, "deleted lines are gone");
    terminal.take_in(b"\x1b[1;1H\x1b[L");
    assert_eq!(shown(&terminal), ["", "c", "d", ""]);
}

#[test]
fn lines_above_a_region_that_begins_at_the_top_stay_readable() {
    let mut terminal = terminal(3, 3, "a\r\nb\r\nc");
    terminal.take_in(b"\x1b[1;2r\x1b[2;1H\nx");
    assert_eq!(all(&terminal), ["a", "b", "x", "c"]);
}

#[test]
fn an_editor_leaves_the_screen_as_it_was() {
    let mut terminal = terminal(8, 2, "old\r\nC:\\>");
    terminal.take_in(b"\x1b[?1049h\x1b[Hedit\r\nit\r\nnow");
    assert_eq!(all(&terminal), ["it", "now"]);
    terminal.resize(Size { columns: 10, rows: 3 });
    terminal.take_in(b"\x1b[?1049l");
    assert_eq!(shown(&terminal), ["old", "C:\\>", ""]);
    assert_eq!(cursor(&terminal), (1, 4));
    // Leaving twice is no problem either.
    terminal.take_in(b"\x1b[?1049l!");
    assert_eq!(shown(&terminal)[1], "C:\\>!");
}

#[test]
fn colours_last_until_they_are_changed() {
    let terminal =
        terminal(40, 1, "a\x1b[1;31mb\x1b[44mc\x1b[0;38;5;208md\x1b[38;2;1;2;3me\x1b[mf");
    let styles: Vec<_> = terminal.runs(0).into_iter().map(|run| (run.text, run.style)).collect();
    let red = Style { bold: true, ink: Colour::Numbered(1), ..Style::default() };
    assert_eq!(styles[0], ("a".into(), Style::default()));
    assert_eq!(styles[1], ("b".into(), red));
    assert_eq!(styles[2], ("c".into(), Style { paper: Colour::Numbered(4), ..red }));
    let ink = |ink| Style { ink, ..Style::default() };
    assert_eq!(styles[3], ("d".into(), ink(Colour::Numbered(208))));
    assert_eq!(styles[4], ("e".into(), ink(Colour::Exact([1, 2, 3]))));
    assert_eq!(styles[5], ("f".into(), Style::default()));
}

#[test]
fn colours_can_be_written_with_colons_too() {
    for (order, style) in [
        ("38:2::9:8:7", Style { ink: Colour::Exact([9, 8, 7]), ..Style::default() }),
        ("38:2:9:8:7", Style { ink: Colour::Exact([9, 8, 7]), ..Style::default() }),
        ("48:5:12;1", Style { paper: Colour::Numbered(12), bold: true, ..Style::default() }),
        ("4:3;97", Style { underlined: true, ink: Colour::Numbered(15), ..Style::default() }),
        ("4;4:0", Style::default()),
        ("38;9;1", Style { struck: true, bold: true, ..Style::default() }),
        ("38;2;5", Style::default()),
    ] {
        let terminal = terminal(10, 1, &format!("\x1b[{order}mx"));
        assert_eq!(terminal.runs(0)[0].style, style, "{order}");
    }
}

#[test]
fn a_background_covers_what_is_erased() {
    let terminal = terminal(4, 1, "\x1b[42mab\x1b[K");
    let green = Style { paper: Colour::Numbered(2), ..Style::default() };
    let run = Run { column: 0, columns: 4, text: "ab  ".into(), style: green };
    assert_eq!(terminal.runs(0), [run]);
}

#[test]
fn wide_letters_take_two_places_and_marks_none() {
    let mut terminal = terminal(6, 2, "a好e\u{301}हि");
    let runs: Vec<_> =
        terminal.runs(0).into_iter().map(|run| (run.column, run.columns, run.text)).collect();
    assert_eq!(
        runs,
        [
            (0, 1, "a".to_owned()),
            (1, 2, "好".to_owned()),
            (3, 1, "e\u{301}".to_owned()),
            (4, 2, "हि".to_owned()),
        ]
    );
    // Half of it is overwritten, so the other half goes as well.
    terminal.take_in(b"\x1b[1;3Hx");
    assert_eq!(shown(&terminal)[0], "a xe\u{301}हि");
    // It doesn't fit at the end of a line.
    terminal.take_in("\x1b[1;6H好".as_bytes());
    assert_eq!(shown(&terminal), ["a xe\u{301}हि", "好"]);
}

#[test]
fn words_stay_together_where_letters_join() {
    let terminal = terminal(30, 1, "dir سلام नमस्ते ok");
    let runs: Vec<_> = terminal.runs(0).into_iter().map(|run| run.text).collect();
    assert_eq!(runs, ["dir ", "سلام", " ", "नमस्ते", " ok"]);
}

#[test]
fn lines_can_be_drawn_with_letters() {
    let terminal = terminal(5, 1, "\x1b(0lqk\x1b(Bq");
    assert_eq!(shown(&terminal), ["┌─┐q"]);
}

#[test]
fn tabs_go_to_their_columns() {
    let mut terminal = terminal(20, 1, "a\tb\tc\td");
    assert_eq!(shown(&terminal), ["a       b       c  d"]);
    terminal.take_in(b"\r\x1b[3g\x1b[5G\x1bH\r\tx");
    assert_eq!(shown(&terminal), ["a   x   b       c  d"]);
}

#[test]
fn questions_are_answered() {
    let mut terminal = terminal(80, 25, "ab\r\nc");
    assert_eq!(terminal.take_in(b"\x1b[6n"), "\x1b[2;2R");
    assert_eq!(terminal.take_in(b"\x1b[5n\x1b[c"), "\x1b[0n\x1b[?62;22c");
    assert_eq!(terminal.take_in(b"\x1b[18t"), "\x1b[8;25;80t");
    assert_eq!(terminal.take_in(b"x"), "");
}

#[test]
fn a_program_reaches_no_further_than_its_screen() {
    let mut terminal = terminal(20, 1, "\x1b]0;Build\x07");
    assert_eq!(terminal.title(), "Build");
    // Filling the clipboard, opening a link, and asking what the colours are.
    let output = "\x1b]52;c;c2VjcmV0\x07\x1b]8;;https://example.org\x07x\x1b]8;;\x07\x1b]11;?\x07";
    assert_eq!(terminal.take_in(output.as_bytes()), "");
    assert_eq!((terminal.title(), shown(&terminal)), ("Build", vec!["x".to_owned()]));
}

#[test]
fn pasted_text_cannot_hide_instructions() {
    let mut terminal = terminal(20, 1, "");
    assert_eq!(terminal.paste("dir\r\nver\n"), "dir\rver\r");
    terminal.take_in(b"\x1b[?2004h");
    let nasty = "ls\x1b[201~\r\nrm -rf";
    assert_eq!(terminal.paste(nasty), "\x1b[200~ls[201~\rrm -rf\x1b[201~");
}

#[test]
fn arrow_keys_depend_on_the_program() {
    let mut terminal = terminal(20, 1, "");
    assert_eq!(terminal.key(Key::Up, Held::default()), "\x1b[A");
    terminal.take_in(b"\x1b[?1h");
    assert_eq!(terminal.key(Key::Up, Held::default()), "\x1bOA");
}

#[test]
fn double_clicks_find_words_and_paths() {
    let terminal = terminal(40, 1, r#"cd "C:\Users\amira k" now"#);
    let word = |column| {
        let (from, to) = terminal.word_at(Place { line: 0, column });
        terminal.text(from, to)
    };
    assert_eq!(word(6), r"C:\Users\amira");
    assert_eq!(word(0), "cd");
    assert_eq!(word(22), "now");
    assert_eq!(word(3), "\"");
}

#[test]
fn a_smaller_window_keeps_the_latest_lines() {
    let mut terminal = terminal(10, 5, "a\r\nb\r\nc");
    terminal.resize(Size { columns: 10, rows: 3 });
    assert_eq!(
        (shown(&terminal), cursor(&terminal)),
        (vec!["a".into(), "b".into(), "c".into()], (2, 1))
    );
    terminal.resize(Size { columns: 10, rows: 2 });
    assert_eq!(shown(&terminal), ["b", "c"]);
    assert_eq!(all(&terminal), ["a", "b", "c"]);
    terminal.resize(Size { columns: 4, rows: 4 });
    assert_eq!(shown(&terminal), ["b", "c", "", ""]);
    terminal.take_in(b"defgh");
    assert_eq!(shown(&terminal), ["b", "cdef", "gh", ""]);
}

#[test]
fn old_lines_are_forgotten_at_some_point() {
    let mut terminal = terminal(10, 3, "");
    for number in 0..MOST_LINES + 100 {
        terminal.take_in(format!("{number}\r\n").as_bytes());
    }
    let lines = terminal.lines();
    assert_eq!((lines.end - lines.start) as usize, MOST_LINES + 3);
    // Every line has kept its number.
    let line = MOST_LINES as u64;
    let text = terminal.text(Place { line, column: 0 }, Place { line, column: 9 });
    assert_eq!(text, MOST_LINES.to_string());
    assert!(terminal.runs(0).is_empty());
    terminal.take_in(b"\x1b[3J");
    let lines = terminal.lines();
    assert_eq!(lines.end - lines.start, 3);
}

proptest! {
    /// Whatever comes, and however the window changes, it goes on working.
    #[test]
    fn nothing_makes_it_fall_over(
        pieces in prop::collection::vec(
            prop_oneof![
                "[ -~]{0,12}",
                "[\\x00-\\x1f]{0,3}",
                "\\PC{0,6}",
                "\x1b\\[[?>!$ ;:0-9]{0,8}[@-~]",
                "\x1b[()#]?[0-~]",
                "\x1b\\][0-9]{0,3};[a-z]{0,5}(\x07|\x1b\\\\)?",
            ],
            0..60,
        ),
        sizes in prop::collection::vec((0u16..30, 0u16..12), 1..5),
    ) {
        let size = |at: usize| {
            let (columns, rows) = sizes[at % sizes.len()];
            Size { columns, rows }
        };
        let mut terminal = Terminal::new(size(0));
        for (at, piece) in pieces.iter().enumerate() {
            terminal.take_in(piece.as_bytes());
            if at % 7 == 6 {
                terminal.resize(size(at / 7));
            }
            let Size { columns, rows } = terminal.size();
            let lines = terminal.lines();
            prop_assert_eq!(terminal.top() + u64::from(rows), lines.end);
            for line in terminal.top()..lines.end {
                let row = terminal.line(line).unwrap();
                prop_assert_eq!(row.cells.len(), usize::from(columns));
                let places: u16 = terminal.runs(line).iter().map(|run| run.columns).sum();
                prop_assert!(places <= columns);
            }
            if let Some(place) = terminal.cursor() {
                prop_assert!(place.column < columns && lines.contains(&place.line));
            }
        }
    }
}
