//! Rows and columns, before anybody has decided what they look like.

use std::cmp::Ordering;

use jiff::{Timestamp, civil::Date, tz::TimeZone};

#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Text(String),
    /// How long something took, in milliseconds.
    Time(u64),
    Moment(Timestamp),
    Day(Date),
    Count(u64),
    /// In bytes.
    Memory(u64),
}

const MB: f64 = 1024.0 * 1024.0;

impl Cell {
    /// The way people say it.
    pub fn in_words(&self, zone: &TimeZone) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Time(ms) => time_in_words(*ms),
            Self::Moment(at) => {
                at.to_zoned_datetime(zone.clone()).strftime("%-d %b %Y, %H:%M").to_string()
            }
            Self::Day(day) => day.strftime("%a %-d %b %Y").to_string(),
            Self::Count(count) => count.to_string(),
            Self::Memory(bytes) => match megabytes(*bytes) {
                many if many >= 1024.0 => format!("{:.1} GB", many / 1024.0),
                some if some >= 10.0 => format!("{some:.0} MB"),
                few => format!("{few:.1} MB"),
            },
        }
    }

    /// Its size compared to others in the same column, or `None` for words.
    pub fn size(&self) -> Option<f64> {
        match self {
            Self::Time(size) | Self::Count(size) | Self::Memory(size) => Some(*size as f64),
            Self::Text(_) | Self::Moment(_) | Self::Day(_) => None,
        }
    }

    fn compare(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Text(one), Self::Text(other)) => {
                one.to_lowercase().cmp(&other.to_lowercase()).then_with(|| one.cmp(other))
            }
            (Self::Moment(one), Self::Moment(other)) => one.cmp(other),
            (Self::Day(one), Self::Day(other)) => one.cmp(other),
            _ => self.size().partial_cmp(&other.size()).unwrap_or(Ordering::Equal),
        }
    }
}

pub(crate) fn megabytes(bytes: u64) -> f64 {
    bytes as f64 / MB
}

/// Such as "2 h 5 min", "12 min" or "40 s".
fn time_in_words(ms: u64) -> String {
    let seconds = (ms + 500) / 1000;
    let minutes = (seconds + 30) / 60;
    match (seconds, minutes / 60, minutes % 60) {
        (0..60, ..) => format!("{seconds} s"),
        (_, 0, minutes) => format!("{minutes} min"),
        (_, hours, 0) => format!("{hours} h"),
        (_, hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// How much room a column needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    /// A number or a time.
    Small,
    /// A date with its time.
    Medium,
    /// A name.
    Name,
    /// A title or an address.
    Wide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Column {
    pub title: &'static str,
    pub width: Width,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Cell>>,
    /// The column that says how much. The largest rows are the most interesting.
    pub measure: usize,
}

impl Table {
    /// Rows that are equal in this column stay in their order.
    pub fn sort_by(&mut self, column: usize, descending: bool) {
        self.rows.sort_by(|one, other| {
            let order = match (one.get(column), other.get(column)) {
                (Some(one), Some(other)) => one.compare(other),
                _ => Ordering::Equal,
            };
            if descending { order.reverse() } else { order }
        });
    }

    /// Everything in the column that says how much, added up.
    pub fn total(&self) -> u64 {
        let sizes = self.rows.iter().filter_map(|row| match row.get(self.measure) {
            Some(Cell::Time(size) | Cell::Count(size)) => Some(*size),
            _ => None,
        });
        sizes.sum()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// One of each kind.
    pub(crate) fn example() -> Table {
        let column = |title, width| Column { title, width };
        let row = |name: &str, seconds: u64, at, students, memory| {
            vec![
                Cell::Text(name.into()),
                Cell::Time(seconds * 1000),
                Cell::Moment(Timestamp::from_second(at).unwrap()),
                Cell::Day(Date::new(2026, 12, 29).unwrap()),
                Cell::Count(students),
                Cell::Memory(memory),
            ]
        };
        Table {
            columns: vec![
                column("Page", Width::Wide),
                column("In front", Width::Small),
                column("Last seen", Width::Medium),
                column("Day", Width::Medium),
                column("Students", Width::Small),
                column("Most memory", Width::Small),
            ],
            rows: vec![
                row("Rivers, and \"lakes\"", 3661, 0, 3, 3 << 19),
                row("=cmd|'/c calc'!A0", 30 * 3600, 1, 0, 0),
            ],
            measure: 1,
        }
    }

    #[test]
    fn numbers_read_like_people_say_them() {
        let zone = TimeZone::UTC;
        let words = |cell: Cell| cell.in_words(&zone);
        for (ms, text) in [
            (0, "0 s"),
            (59_400, "59 s"),
            (60_000, "1 min"),
            (3_599_000, "1 h"),
            (3_600_000, "1 h"),
            (7_500_000, "2 h 5 min"),
        ] {
            assert_eq!(words(Cell::Time(ms)), text);
        }
        assert_eq!(words(Cell::Memory(5 << 20)), "5.0 MB");
        assert_eq!(words(Cell::Memory(300 << 20)), "300 MB");
        assert_eq!(words(Cell::Memory(3 << 30)), "3.0 GB");
        assert_eq!(words(Cell::Moment(Timestamp::UNIX_EPOCH)), "1 Jan 1970, 00:00");
        assert_eq!(words(Cell::Day(Date::new(2026, 12, 29).unwrap())), "Tue 29 Dec 2026");
    }

    #[test]
    fn rows_can_be_put_in_order() {
        let column = Column { title: "", width: Width::Name };
        let row = |name: &str, time| vec![Cell::Text(name.into()), Cell::Time(time)];
        let mut table = Table {
            columns: vec![column; 2],
            rows: vec![row("ben", 1), row("Amira", 9), row("chloe", 9)],
            measure: 1,
        };
        let names = |table: &Table| -> Vec<String> {
            table.rows.iter().map(|row| row[0].in_words(&TimeZone::UTC)).collect()
        };
        table.sort_by(0, false);
        assert_eq!(names(&table), ["Amira", "ben", "chloe"]);
        table.sort_by(1, true);
        assert_eq!(names(&table), ["Amira", "chloe", "ben"]);
        table.sort_by(7, true);
        assert_eq!(table.total(), 19);
    }
}
