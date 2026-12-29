//! Reads tables that other programs have written as text.

use crate::csv::BYTE_ORDER_MARK;

/// Rows of cells, as they are in the file. Lines without any text are left out.
///
/// Excel separates cells with commas in some countries and with semicolons in others.
/// Both are understood, and so are tabs.
pub fn read_csv(text: &str) -> Vec<Vec<String>> {
    let text = text.trim_start_matches(BYTE_ORDER_MARK);
    let separator = separator(text);
    let mut rows = Vec::new();
    let mut row = vec![String::new()];
    let mut letters = text.chars().peekable();
    let mut is_quoted = false;
    while let Some(letter) = letters.next() {
        let cell = row.last_mut().expect("a row has a cell from the beginning");
        match letter {
            '"' if is_quoted => match letters.peek() {
                Some('"') => cell.extend(letters.next()),
                _ => is_quoted = false,
            },
            _ if is_quoted => cell.push(letter),
            '"' if cell.trim().is_empty() => {
                cell.clear();
                is_quoted = true;
            }
            '\r' | '\n' => rows.push(std::mem::replace(&mut row, vec![String::new()])),
            _ if letter == separator => row.push(String::new()),
            _ => cell.push(letter),
        }
    }
    rows.push(row);
    for cell in rows.iter_mut().flatten() {
        *cell = plain(cell.trim()).to_owned();
    }
    rows.retain(|row| row.iter().any(|cell| !cell.is_empty()));
    rows
}

/// Takes away what [`to_csv`](crate::to_csv) puts in front of a text that a spreadsheet
/// would take for a formula.
fn plain(cell: &str) -> &str {
    match cell.strip_prefix('\'') {
        Some(text) if text.starts_with(['=', '+', '-', '@']) => text,
        _ => cell,
    }
}

/// The one that is used most in the first line that has any.
fn separator(text: &str) -> char {
    for line in text.lines() {
        let mut is_quoted = false;
        let mut counts = [(',', 0), (';', 0), ('\t', 0)];
        for letter in line.chars() {
            is_quoted ^= letter == '"';
            if let Some((_, count)) =
                counts.iter_mut().find(|(separator, _)| !is_quoted && *separator == letter)
            {
                *count += 1;
            }
        }
        // The first of those that are used equally often.
        let most = counts.iter().rev().max_by_key(|(_, count)| *count);
        if let Some((separator, 1..)) = most {
            return *separator;
        }
    }
    ','
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;
    use proptest::prelude::*;

    use super::*;
    use crate::{Cell, Column, Table, Width, to_csv};

    #[test]
    fn every_way_to_separate_cells_is_understood() {
        let wanted = [["PC", "Name"], ["LAB-01", "Khan, Amira"]];
        for text in [
            "PC,Name\r\nLAB-01,\"Khan, Amira\"\r\n",
            "PC;Name\nLAB-01;Khan, Amira",
            "PC\tName\n\n  LAB-01 \t Khan, Amira\n;\n",
            "\"PC\",\"Name\"\r\"LAB-01\",\"Khan, Amira\"",
        ] {
            let mut rows = read_csv(text);
            rows.truncate(2);
            assert_eq!(rows, wanted, "{text:?}");
        }
        assert_eq!(read_csv("One\nTwo"), [["One"], ["Two"]]);
        assert!(read_csv("").is_empty() && read_csv("\r\n;;;\r\n").is_empty());
    }

    #[test]
    fn quotes_may_hold_anything() {
        let rows = read_csv("a,\"two\r\nlines and \"\"quotes\"\"\",c\nTim \"T\" Lee,,");
        assert_eq!(rows[0], ["a", "two\r\nlines and \"quotes\"", "c"]);
        assert_eq!(rows[1], ["Tim \"T\" Lee", "", ""]);
        // One that is never closed swallows the rest, but nothing breaks.
        assert_eq!(read_csv("a,\"b\nc"), [["a", "b\nc"]]);
    }

    proptest! {
        #[test]
        fn what_was_written_is_read_again(
            cells in prop::collection::vec("[a-zé=+@;,\"0-9-][ -~\r\n]{0,12}[a-z\"]", 2..12),
        ) {
            let column = |title| Column { title, width: Width::Name };
            let table = Table {
                columns: vec![column("One"), column("Two")],
                measure: 0,
                rows: cells.chunks_exact(2)
                    .map(|pair| pair.iter().map(|cell| Cell::Text(cell.clone())).collect())
                    .collect(),
            };
            let bytes = to_csv(&table, &TimeZone::UTC);
            let rows = read_csv(std::str::from_utf8(&bytes).unwrap());
            prop_assert_eq!(&rows[0], &["One", "Two"]);
            for (row, pair) in rows[1..].iter().zip(cells.chunks_exact(2)) {
                prop_assert_eq!(row, pair);
            }
        }

        #[test]
        fn nothing_breaks_it(text in "[a,;\t\"'\r\n ]{0,40}") {
            read_csv(&text);
        }
    }
}
