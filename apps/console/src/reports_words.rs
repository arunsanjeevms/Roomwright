//! What reports look like in words, and how their numbers become a picture.

use std::ops::Range;

use jiff::{
    ToSpan,
    civil::{Date, DateTime},
    tz::TimeZone,
};
use rw_proto::{SiteDetail, UsageSettings};
use rw_report::{About, By, Cell, Table, Width};

use crate::ui::{NotesForm, ReportColumn, ReportDay, ReportTick};

/// More rows than this nobody reads on a screen. A saved file has all of them.
pub const MOST_ROWS: usize = 2_000;
/// More columns than this in the picture are too thin. Weeks take their place.
const MOST_DAYS: usize = 120;
/// So many days at most are named below the picture.
const MOST_LABELS: usize = 12;
const MINUTE: u64 = 60 * 1000;

/// How many days notes are kept, in the order of the choices.
pub const KEPT_THERE: [(u16, &str); 5] =
    [(7, "1 week"), (14, "2 weeks"), (30, "30 days"), (90, "90 days"), (366, "1 year")];
pub const KEPT_HERE: [(u16, &str); 5] =
    [(30, "30 days"), (90, "90 days"), (183, "Half a year"), (366, "1 year"), (1096, "3 years")];

/// Which notes count, in the order of the choices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Period {
    Today,
    Yesterday,
    #[default]
    Week,
    Month,
    ThisMonth,
    LastMonth,
    All,
    /// From one day to another. This one has to be the last.
    Days,
}

impl Period {
    pub const ALL: [Self; 8] = [
        Self::Today,
        Self::Yesterday,
        Self::Week,
        Self::Month,
        Self::ThisMonth,
        Self::LastMonth,
        Self::All,
        Self::Days,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Yesterday => "Yesterday",
            Self::Week => "Last 7 days",
            Self::Month => "Last 30 days",
            Self::ThisMonth => "This month",
            Self::LastMonth => "Last month",
            Self::All => "All notes",
            Self::Days => "Certain days…",
        }
    }

    /// The first and the last day. `None` for all days there are, and for those that
    /// somebody has yet to type.
    pub fn days(self, today: Date) -> Option<(Date, Date)> {
        let ago = |days: i64| today.checked_sub(days.days()).unwrap_or(today);
        let first = today.first_of_month();
        Some(match self {
            Self::Today => (today, today),
            Self::Yesterday => (ago(1), ago(1)),
            Self::Week => (ago(6), today),
            Self::Month => (ago(29), today),
            Self::ThisMonth => (first, today),
            Self::LastMonth => {
                let end = first.yesterday().unwrap_or(first);
                (end.first_of_month(), end)
            }
            Self::All | Self::Days => return None,
        })
    }
}

/// From the beginning of the first day to the end of the last, in milliseconds.
pub fn time_of(first: Date, last: Date, zone: &TimeZone) -> Range<i64> {
    let begins = |day: Date| {
        let moment = zone.to_timestamp(DateTime::from(day));
        moment.map_or(0, |moment| moment.as_millisecond())
    };
    begins(first)..last.tomorrow().map_or(i64::MAX, begins)
}

/// Reads a day the way people write it.
pub fn parse_day(text: &str) -> Option<Date> {
    let text = text.trim();
    ["%Y-%m-%d", "%d.%m.%Y", "%d %b %Y", "%d %B %Y"]
        .iter()
        .find_map(|format| Date::strptime(format, text).ok())
}

/// Such as "22 to 29 Dec 2026".
pub fn days_in_words(first: Date, last: Date) -> String {
    let whole = |day: Date| day.strftime("%-d %b %Y").to_string();
    if first == last {
        whole(first)
    } else if first.first_of_month() == last.first_of_month() {
        format!("{} to {}", first.day(), whole(last))
    } else if first.year() == last.year() {
        format!("{} to {}", first.strftime("%-d %b"), whole(last))
    } else {
        format!("{} to {}", whole(first), whole(last))
    }
}

pub fn about_label(about: About) -> &'static str {
    match about {
        About::Programs => "Programs",
        About::Websites => "Websites",
        About::Attendance => "Time at the PC",
        About::Processes => "Everything that ran",
    }
}

pub fn way_label(about: About, by: By) -> &'static str {
    match (by, about) {
        (By::Thing, About::Websites) => "By website",
        (By::Thing, _) => "By program",
        (By::Page, _) => "By page",
        (By::Student, _) => "By student",
        (By::Pc, _) => "By PC",
        (By::Day, _) => "By day",
        (By::Each, _) => "One by one",
    }
}

fn long_in_words(about: About) -> &'static str {
    match about {
        About::Programs | About::Websites => "in front",
        About::Attendance => "signed in",
        About::Processes => "of processor time",
    }
}

/// How much there is altogether, and how many rows make it up.
pub fn sum_in_words(table: &Table, about: About, by: By, zone: &TimeZone) -> (String, String) {
    let total = Cell::Time(table.total()).in_words(zone);
    let sum = format!("{total} {}", long_in_words(about));
    let (one, many) = match (by, about) {
        (By::Thing, About::Websites) => ("website", "websites"),
        (By::Thing, _) => ("program", "programs"),
        (By::Page, _) => ("page", "pages"),
        (By::Student, _) => ("student", "students"),
        (By::Pc, _) => ("PC", "PCs"),
        (By::Day, _) => ("day", "days"),
        (By::Each, _) => ("entry", "entries"),
    };
    let rows = table.rows.len();
    let count = if rows == 1 { format!("1 {one}") } else { format!("{} {many}", grouped(rows)) };
    if rows > MOST_ROWS {
        let shown = grouped(MOST_ROWS);
        (sum, format!("{count}. Here are the first {shown}, and a saved file has all of them"))
    } else {
        (sum, count)
    }
}

/// With a comma after the thousands.
pub fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// Whether a row's length is worth a bar. Days have a picture of their own, and single
/// times are in the order of the clock.
fn has_bars(by: By) -> bool {
    !matches!(by, By::Day | By::Each)
}

/// The columns, how wide they are at least, and how many shares of the rest there are.
pub fn columns(table: &Table, by: By) -> (Vec<ReportColumn>, f32, f32) {
    let mut columns: Vec<ReportColumn> = table
        .columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let has_bar = index == table.measure && has_bars(by);
            // With room for the mark that says how the table is sorted.
            let title = column.title.chars().count() as f32 * 7.6 + 20.0;
            let (width, share) = match column.width {
                _ if has_bar => (224.0, 1.0),
                Width::Small => (title.max(90.0), 0.0),
                Width::Medium => (146.0, 0.0),
                Width::Name => (130.0, 1.0),
                Width::Wide => (170.0, 2.0),
            };
            ReportColumn {
                title: column.title.into(),
                width,
                share,
                is_number: column.width == Width::Small,
                has_bar,
            }
        })
        .collect();
    // Numbers alone spread out evenly.
    if columns.iter().all(|column| column.share == 0.0) {
        columns.iter_mut().for_each(|column| column.share = 1.0);
    }
    let width = columns.iter().map(|column| column.width).sum();
    let share = columns.iter().map(|column| column.share).sum();
    (columns, width, share)
}

/// The largest number in the column that says how much.
pub fn largest(table: &Table) -> f64 {
    let sizes = table.rows.iter().filter_map(|row| row.get(table.measure)?.size());
    sizes.fold(0.0, f64::max)
}

/// The time of every day as columns next to each other.
#[derive(Default)]
pub struct Chart {
    pub title: String,
    pub words: String,
    pub days: Vec<ReportDay>,
    pub ticks: Vec<ReportTick>,
}

/// Empty if there are too few days for a picture.
pub fn chart(table: &Table, about: About, zone: &TimeZone) -> Chart {
    let mut days: Vec<(Date, u64)> = table
        .rows
        .iter()
        .filter_map(|row| match (row.first()?, row.get(table.measure)?) {
            (Cell::Day(day), Cell::Time(time)) => Some((*day, *time)),
            _ => None,
        })
        .collect();
    days.sort_unstable();
    let (Some((first, _)), Some((last, _))) = (days.first().copied(), days.last().copied()) else {
        return Chart::default();
    };
    if first == last {
        return Chart::default();
    }
    let since = |day: Date| day.duration_since(first).as_hours() as usize / 24;
    let by_week = since(last) >= MOST_DAYS;
    // Weeks begin on Monday.
    let lead = if by_week { first.weekday().to_monday_zero_offset() as usize } else { 0 };
    let step = if by_week { 7 } else { 1 };
    let mut times = vec![0_u64; (since(last) + lead) / step + 1];
    for (day, time) in &days {
        times[(since(*day) + lead) / step] += time;
    }
    let most = times.iter().copied().max().unwrap_or(0);
    let (tick, count) = scale(most);
    let top = (tick * count).max(1) as f64;
    let every = times.len().div_ceil(MOST_LABELS);
    let words = |time: u64| Cell::Time(time).in_words(zone);
    let day_at = |index: usize| {
        let offset = (index * step) as i64 - lead as i64;
        first.checked_add(offset.days()).unwrap_or(first)
    };
    let title_of = |day: Date| match by_week {
        true => format!("Week from {}", day.strftime("%-d %b %Y")),
        false => day.strftime("%a %-d %b %Y").to_string(),
    };
    let columns = times.iter().enumerate().map(|(index, time)| {
        let day = day_at(index);
        let is_named = index.is_multiple_of(every);
        ReportDay {
            title: title_of(day).into(),
            value: words(*time).into(),
            size: (*time as f64 / top) as f32,
            label: if is_named { day.strftime("%-d %b").to_string() } else { String::new() }.into(),
        }
    });
    let longest = times.iter().position(|time| *time == most).unwrap_or(0);
    let what = match about {
        About::Programs | About::Websites => "Time in front",
        About::Attendance => "Time signed in",
        About::Processes => "Processor time",
    };
    let title = format!("{what} each {}", if by_week { "week" } else { "day" });
    Chart {
        words: format!("{title}. The most: {}, {}", title_of(day_at(longest)), words(most)),
        title,
        days: columns.collect(),
        ticks: (0..=count)
            .map(|index| ReportTick {
                at: index as f32 / count as f32,
                label: if index == 0 { "0".into() } else { words(tick * index).into() },
            })
            .collect(),
    }
}

/// A round time and how many of it reach up to this.
fn scale(most: u64) -> (u64, u64) {
    const STEPS: [u64; 13] = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1200, 3000, 6000];
    const MOST: u64 = 4;
    let rounds = STEPS.iter().map(|minutes| minutes * MINUTE);
    let step = rounds.clone().find(|step| most <= step * MOST).unwrap_or_else(|| {
        let largest = 6000 * MINUTE;
        most.div_ceil(largest * MOST) * largest
    });
    (step, most.div_ceil(step).max(1))
}

/// The dialog for this choice, or for the usual one if nobody has chosen yet.
pub fn form_of(notes: Option<UsageSettings>, keep_days: u16) -> NotesForm {
    let usual = UsageSettings {
        programs: true,
        sites: SiteDetail::Names,
        processes: false,
        ..UsageSettings::default()
    };
    let notes = notes.unwrap_or(usual);
    let pick = |choices: &[(u16, &str)], days: u16| {
        let last = choices.len() - 1;
        choices.iter().position(|(choice, _)| days <= *choice).unwrap_or(last) as i32
    };
    NotesForm {
        programs: notes.programs,
        sites: match notes.sites {
            SiteDetail::Nothing => 0,
            SiteDetail::Names => 1,
            SiteDetail::Pages => 2,
        },
        processes: notes.processes,
        kept_there: pick(&KEPT_THERE, notes.keep_days),
        kept_here: pick(&KEPT_HERE, keep_days),
    }
}

/// What PCs note after this choice, and how long this console keeps it.
pub fn choice_of(form: &NotesForm) -> (UsageSettings, u16) {
    let days = |choices: &[(u16, &str)], index: i32| {
        choices[usize::try_from(index).unwrap_or(0).min(choices.len() - 1)].0
    };
    let notes = UsageSettings {
        programs: form.programs,
        sites: match form.sites {
            0 => SiteDetail::Nothing,
            1 => SiteDetail::Names,
            _ => SiteDetail::Pages,
        },
        processes: form.processes,
        keep_days: days(&KEPT_THERE, form.kept_there),
    };
    (notes, days(&KEPT_HERE, form.kept_here))
}

/// What is noted, such as "programs and every web page".
pub fn notes_in_words(notes: &UsageSettings) -> String {
    let sites = match notes.sites {
        SiteDetail::Nothing => None,
        SiteDetail::Names => Some("names of websites"),
        SiteDetail::Pages => Some("every web page"),
    };
    let parts = [notes.programs.then_some("programs"), sites];
    let runs = notes.processes.then_some("everything that runs");
    let parts: Vec<&str> = parts.into_iter().chain([runs]).flatten().collect();
    match parts.as_slice() {
        [] => "nothing".to_owned(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use rw_report::Column;

    use super::*;

    fn day(year: i16, month: i8, day: i8) -> Date {
        Date::new(year, month, day).unwrap()
    }

    #[test]
    fn a_period_begins_and_ends_with_a_day() {
        let today = day(2026, 3, 4);
        let days = |period: Period| period.days(today);
        assert_eq!(days(Period::Today), Some((today, today)));
        assert_eq!(days(Period::Yesterday), Some((day(2026, 3, 3), day(2026, 3, 3))));
        assert_eq!(days(Period::Week), Some((day(2026, 2, 26), today)));
        assert_eq!(days(Period::Month), Some((day(2026, 2, 3), today)));
        assert_eq!(days(Period::ThisMonth), Some((day(2026, 3, 1), today)));
        assert_eq!(days(Period::LastMonth), Some((day(2026, 2, 1), day(2026, 2, 28))));
        assert_eq!((days(Period::All), days(Period::Days)), (None, None));
        assert_eq!(Period::ALL.last(), Some(&Period::Days));

        // Summer time begins on this night in London, and the day has only 23 hours.
        let london = TimeZone::get("Europe/London").unwrap();
        let time = time_of(day(2026, 3, 29), day(2026, 3, 29), &london);
        assert_eq!(time.end - time.start, 23 * 60 * 60 * 1000);
        assert_eq!(time_of(day(1970, 1, 1), day(1970, 1, 2), &TimeZone::UTC), 0..172_800_000);
    }

    #[test]
    fn days_are_read_and_written_like_people_do() {
        for text in ["2026-12-01", " 1.12.2026 ", "1 Dec 2026", "01 December 2026"] {
            assert_eq!(parse_day(text), Some(day(2026, 12, 1)), "{text}");
        }
        for text in ["", "1/12/2026", "2026-13-01", "soon"] {
            assert_eq!(parse_day(text), None, "{text}");
        }
        let words = |first, last| days_in_words(first, last);
        assert_eq!(words(day(2026, 12, 1), day(2026, 12, 1)), "1 Dec 2026");
        assert_eq!(words(day(2026, 12, 1), day(2026, 12, 9)), "1 to 9 Dec 2026");
        assert_eq!(words(day(2026, 11, 30), day(2026, 12, 9)), "30 Nov to 9 Dec 2026");
        assert_eq!(words(day(2025, 11, 30), day(2026, 1, 9)), "30 Nov 2025 to 9 Jan 2026");
    }

    fn by_day(times: &[(Date, u64)]) -> Table {
        let column = |title| Column { title, width: Width::Small };
        let rows = times.iter().map(|(day, minutes)| {
            vec![Cell::Day(*day), Cell::Time(minutes * MINUTE), Cell::Count(1)]
        });
        Table {
            columns: vec![column("Day"), column("In front"), column("PCs")],
            rows: rows.collect(),
            measure: 1,
        }
    }

    #[test]
    fn a_chart_has_every_day_and_a_round_scale() {
        let table = by_day(&[(day(2026, 12, 4), 95), (day(2026, 12, 1), 30)]);
        let Chart { title, words, days, ticks } = chart(&table, About::Programs, &TimeZone::UTC);
        assert_eq!(title, "Time in front each day");
        assert_eq!(words, "Time in front each day. The most: Fri 4 Dec 2026, 1 h 35 min");
        let shown: Vec<_> = days.iter().map(|day| (&*day.label, &*day.value)).collect();
        let expected =
            [("1 Dec", "30 min"), ("2 Dec", "0 s"), ("3 Dec", "0 s"), ("4 Dec", "1 h 35 min")];
        assert_eq!(shown, expected);
        let ticks: Vec<_> = ticks.iter().map(|tick| (tick.at, &*tick.label)).collect();
        let labels = ["0", "30 min", "1 h", "1 h 30 min", "2 h"];
        assert_eq!(ticks, [0.0, 0.25, 0.5, 0.75, 1.0].into_iter().zip(labels).collect::<Vec<_>>());
        assert!((days[0].size - 0.25).abs() < 1e-6);

        // A single day is no picture.
        let single = by_day(&[(day(2026, 12, 4), 95)]);
        assert!(chart(&single, About::Programs, &TimeZone::UTC).days.is_empty());
        assert!(chart(&by_day(&[]), About::Programs, &TimeZone::UTC).days.is_empty());
    }

    #[test]
    fn a_school_year_is_drawn_in_weeks() {
        // A Wednesday, and the Monday of the first full week.
        let table = by_day(&[
            (day(2026, 1, 7), 10),
            (day(2026, 1, 11), 10),
            (day(2026, 1, 12), 5),
            (day(2026, 12, 29), 1),
        ]);
        let Chart { title, days, .. } = chart(&table, About::Attendance, &TimeZone::UTC);
        assert_eq!(title, "Time signed in each week");
        assert_eq!((days.len(), &*days[0].title), (52, "Week from 5 Jan 2026"));
        assert_eq!((&*days[0].value, &*days[1].value), ("20 min", "5 min"));
        assert!(days.iter().filter(|day| !day.label.is_empty()).count() <= MOST_LABELS);
    }

    #[test]
    fn a_scale_is_never_too_short_and_never_too_fine() {
        for minutes in [0, 1, 4, 5, 59, 61, 480, 481, 9_000, 24_000, 24_001, 1_000_000] {
            let most = minutes * MINUTE;
            let (step, count) = scale(most);
            assert!(step * count >= most && (1..=4).contains(&count), "{minutes}: {step} {count}");
            assert!(most == 0 || step * (count - 1) < most, "{minutes}: {step} {count}");
        }
    }

    #[test]
    fn a_choice_survives_its_dialog() {
        let form = form_of(None, 90);
        assert!(form.programs && !form.processes && form.sites == 1);
        let (notes, kept) = choice_of(&form);
        assert_eq!((notes.keep_days, kept), (30, 90));
        assert_eq!(notes_in_words(&notes), "programs and names of websites");
        for sites in [SiteDetail::Nothing, SiteDetail::Names, SiteDetail::Pages] {
            for (days, _) in KEPT_THERE {
                let notes =
                    UsageSettings { programs: false, sites, processes: true, keep_days: days };
                for (here, _) in KEPT_HERE {
                    assert_eq!(choice_of(&form_of(Some(notes), here)), (notes, here));
                }
            }
        }
        assert_eq!(notes_in_words(&UsageSettings::default()), "nothing");
        // Somebody may have written another number into the file.
        assert_eq!(choice_of(&form_of(None, 100)).1, 183);
        assert_eq!(choice_of(&form_of(None, u16::MAX)).1, 1096);
    }

    #[test]
    fn only_ranked_rows_have_bars() {
        let table = by_day(&[(day(2026, 12, 4), 95)]);
        let (days, _, share) = columns(&table, By::Day);
        assert!(days.iter().all(|column| !column.has_bar) && share == 3.0);
        let (ranked, width, share) = columns(&table, By::Student);
        assert_eq!(ranked.iter().filter(|column| column.has_bar).count(), 1);
        assert!(ranked[1].has_bar && width > 210.0 && share == 1.0);
        let (sum, count) = sum_in_words(&table, About::Websites, By::Day, &TimeZone::UTC);
        assert_eq!((&*sum, &*count), ("1 h 35 min in front", "1 day"));
        assert_eq!((grouped(999), grouped(14_310)), ("999".into(), "14,310".into()));
    }
}
