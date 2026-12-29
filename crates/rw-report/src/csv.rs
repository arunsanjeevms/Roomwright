//! A table as text that every other program can read.

use std::fmt::Write;

use jiff::tz::TimeZone;

use crate::{
    Cell, Table,
    table::{Column, megabytes},
};

/// Excel takes anything else for the letters of its own country.
pub(crate) const BYTE_ORDER_MARK: &str = "\u{FEFF}";

/// Dates are in this time zone.
pub fn to_csv(table: &Table, zone: &TimeZone) -> Vec<u8> {
    let mut text = String::from(BYTE_ORDER_MARK);
    let mut line = |cells: &mut dyn Iterator<Item = String>| {
        for (index, cell) in cells.enumerate() {
            if index > 0 {
                text.push(',');
            }
            text += &cell;
        }
        text += "\r\n";
    };
    line(&mut (0..table.columns.len()).map(|column| quoted(&title(table, column))));
    for row in &table.rows {
        line(&mut row.iter().map(|cell| written(cell, zone)));
    }
    text.into_bytes()
}

/// What a column is called, with its unit if a number would be unclear without.
pub(crate) fn title(table: &Table, column: usize) -> String {
    let title = table.columns.get(column).map_or("", |Column { title, .. }| title);
    match table.rows.first().and_then(|row| row.get(column)) {
        Some(Cell::Memory(_)) => format!("{title} (MB)"),
        _ => title.to_owned(),
    }
}

fn written(cell: &Cell, zone: &TimeZone) -> String {
    match cell {
        Cell::Text(text) => quoted(&harmless(text)),
        Cell::Time(ms) => {
            let seconds = (ms + 500) / 1000;
            format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
        }
        Cell::Moment(at) => {
            at.to_zoned_datetime(zone.clone()).strftime("%Y-%m-%d %H:%M:%S").to_string()
        }
        Cell::Day(day) => day.strftime("%Y-%m-%d").to_string(),
        Cell::Count(count) => count.to_string(),
        Cell::Memory(bytes) => format!("{:.1}", megabytes(*bytes)),
    }
}

/// Spreadsheets take some texts for a formula and would carry it out. The title of a web
/// page can be anything.
fn harmless(text: &str) -> String {
    if text.starts_with(['=', '+', '-', '@', '\t', '\r', '\n']) {
        format!("'{text}")
    } else {
        text.to_owned()
    }
}

fn quoted(text: &str) -> String {
    if !text.contains([',', '"', '\r', '\n']) {
        return text.to_owned();
    }
    let mut quoted = String::with_capacity(text.len() + 2);
    let _ = write!(quoted, "\"{}\"", text.replace('"', "\"\""));
    quoted
}

#[cfg(test)]
mod tests {
    use jiff::{Timestamp, civil::Date};

    use super::*;
    use crate::table::tests::example;

    #[test]
    fn a_table_becomes_lines() {
        let bytes = to_csv(&example(), &TimeZone::UTC);
        let text = String::from_utf8(bytes).unwrap();
        let lines: Vec<_> = text.strip_prefix(BYTE_ORDER_MARK).unwrap().split("\r\n").collect();
        assert_eq!(
            lines,
            [
                "Page,In front,Last seen,Day,Students,Most memory (MB)",
                "\"Rivers, and \"\"lakes\"\"\",1:01:01,1970-01-01 00:00:00,2026-12-29,3,1.5",
                "'=cmd|'/c calc'!A0,30:00:00,1970-01-01 00:00:01,2026-12-29,0,0.0",
                "",
            ]
        );
    }

    #[test]
    fn nothing_that_looks_like_a_formula_stays_one() {
        for text in ["=1+1", "+1", "-1", "@SUM(A1)", "\t=1"] {
            assert!(harmless(text).starts_with('\''), "{text}");
        }
        assert_eq!(harmless("a=1"), "a=1");
        // Dates are our own.
        let day = Cell::Day(Date::new(2026, 1, 2).unwrap());
        assert_eq!(written(&day, &TimeZone::UTC), "2026-01-02");
        assert_eq!(
            written(&Cell::Moment(Timestamp::UNIX_EPOCH), &TimeZone::fixed(jiff::tz::offset(2))),
            "1970-01-01 02:00:00"
        );
    }
}
