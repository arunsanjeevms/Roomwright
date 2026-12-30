//! How recordings are described to the teacher.

use jiff::{Timestamp, tz::TimeZone};
use rw_console::{Recorded, RecordedAs, RecordingNow, SendState};
use rw_proto::files::amount;

use crate::{
    storage_form,
    ui::{RecordingRow, TapeState},
};

/// How things stand on a desk.
pub fn state(now: &RecordingNow) -> TapeState {
    match now {
        RecordingNow { problem: Some(_), .. } => TapeState::Problem,
        RecordingNow { since: Some(_), .. } => TapeState::Running,
        _ => TapeState::Waiting,
    }
}

/// Those whose screens are in this state.
fn in_state(all: &[(String, RecordingNow)], wanted: TapeState) -> Vec<&(String, RecordingNow)> {
    all.iter().filter(|(_, now)| state(now) == wanted).collect()
}

/// A short text for the edge of the window, and whether it's about a problem. Empty if
/// nobody is recorded.
pub fn chip(all: &[(String, RecordingNow)]) -> (String, bool) {
    let [failed, running, waiting] =
        [TapeState::Problem, TapeState::Running, TapeState::Waiting].map(|it| in_state(all, it));
    match (failed.as_slice(), running.as_slice(), waiting.as_slice()) {
        ([], [], []) => (String::new(), false),
        ([], [], [(name, _)]) => (format!("Waiting to record {name}"), false),
        ([], [], many) => (format!("Waiting to record {} screens", many.len()), false),
        ([], [(name, _)], _) => (format!("Recording {name}"), false),
        ([], many, _) => (format!("Recording {} screens", many.len()), false),
        ([(name, _)], ..) => (format!("Can't record {name}"), true),
        (many, ..) => (format!("Can't record {} screens", many.len()), true),
    }
}

/// The same with everything that matters, for the dialog.
pub fn sentence(all: &[(String, RecordingNow)], at: Timestamp, zone: &TimeZone) -> String {
    let mut parts = Vec::new();
    let failed = in_state(all, TapeState::Problem);
    if let Some((_, RecordingNow { problem: Some(reason), .. })) = failed.first() {
        let count = failed.len();
        let of = if count == 1 { "" } else { "The first reason: " };
        parts.push(format!("{} can't be recorded. {of}{}.", names(&failed), first_up(reason, of)));
    }
    let running = in_state(all, TapeState::Running);
    let since = running.iter().filter_map(|(_, now)| now.since).min();
    if let Some(since) = since {
        let since = moment(since, at, zone);
        let since = since.strip_prefix("Today ").unwrap_or(&since).to_owned();
        parts.push(format!("{} is being recorded since {since}.", names(&running)));
        if running.len() > 1 {
            let last = parts.pop().unwrap_or_default();
            parts.push(last.replacen(" is being ", " are being ", 1));
        }
    }
    let waiting = in_state(all, TapeState::Waiting);
    match waiting.as_slice() {
        [] => {}
        [(name, _)] => parts.push(format!("{name} is recorded as soon as somebody is signed in.")),
        many => parts
            .push(format!("{} others are recorded as soon as somebody is signed in.", many.len())),
    }
    parts.join(" ")
}

/// A reason begins with a capital letter if a sentence does.
fn first_up(reason: &str, before: &str) -> String {
    if before.is_empty() { crate::app::capital(reason) } else { reason.to_owned() }
}

/// "Amira Khan", "Amira Khan and Leo Rossi" or "Amira Khan and 4 others".
fn names(all: &[&(String, RecordingNow)]) -> String {
    match all {
        [] => String::new(),
        [(only, _)] => only.clone(),
        [(first, _), (second, _)] => format!("{first} and {second}"),
        [(first, _), others @ ..] => format!("{first} and {} others", others.len()),
    }
}

/// One line in the list. `now` tells about a recording that is still going on.
pub fn row(
    recorded: &Recorded,
    now: Option<&RecordingNow>,
    sending: Option<&SendState>,
    chosen: bool,
    at: Timestamp,
    zone: &TimeZone,
) -> RecordingRow {
    let entry = &recorded.entry;
    let began = began(recorded);
    let bytes = match (now, recorded.is_running) {
        (Some(now), true) => now.bytes,
        _ => entry.bytes,
    };
    let time = match entry.length {
        Some(length) => how_long(length),
        None if recorded.is_running => {
            format!("{} so far", how_long(at.duration_since(began).as_millis().max(0) as u64))
        }
        None => "interrupted".to_owned(),
    };
    let user = entry.user.as_deref().filter(|user| *user != entry.name);
    let parts = [Some(moment(began, at, zone)), Some(time), user.map(str::to_owned)];
    let kind = match entry.what {
        RecordedAs::Film => None,
        RecordedAs::Pictures => Some("pictures".to_owned()),
        RecordedAs::Voices => Some("conversation".to_owned()),
    };
    let (stored, there) = storage_form::state(sending);
    RecordingRow {
        name: entry.name.as_str().into(),
        note: parts
            .into_iter()
            .chain([kind, there])
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
            .into(),
        size: if bytes == 0 { "".into() } else { amount(bytes).into() },
        chosen,
        running: recorded.is_running,
        sealed: entry.is_sealed,
        stored,
    }
}

pub fn began(recorded: &Recorded) -> Timestamp {
    Timestamp::from_millisecond(recorded.entry.began).unwrap_or_default()
}

/// "Today 10:15" or "14 Sep 2026 10:15".
pub fn moment(when: Timestamp, at: Timestamp, zone: &TimeZone) -> String {
    let when = when.to_zoned_datetime(zone.clone());
    let is_today = when.date() == at.to_zoned_datetime(zone.clone()).date();
    let format = if is_today { "Today %H:%M" } else { "%-d %b %Y %H:%M" };
    when.strftime(format).to_string()
}

/// How long something takes, in words.
pub fn how_long(milliseconds: u64) -> String {
    let some = |count: u64, what: &str| match count {
        1 => format!("1 {what}"),
        count => format!("{count} {what}s"),
    };
    let seconds = milliseconds.div_ceil(1000);
    match (seconds / 3600, seconds / 60 % 60) {
        (0, 0) => some(seconds, "second"),
        (0, minutes) => some(minutes, "minute"),
        (hours, 0) => some(hours, "hour"),
        (hours, minutes) => format!("{} {}", some(hours, "hour"), some(minutes, "minute")),
    }
}

/// Whether every word that was typed fits the student, whoever was signed in, or the day.
pub fn matches(recorded: &Recorded, search: &str, zone: &TimeZone) -> bool {
    let entry = &recorded.entry;
    let day = began(recorded).to_zoned_datetime(zone.clone());
    let text = format!(
        "{} {} {}",
        entry.name,
        entry.user.as_deref().unwrap_or_default(),
        day.strftime("%Y-%m-%d %-d %b %Y %A")
    );
    let text = text.to_lowercase();
    search.to_lowercase().split_whitespace().all(|word| text.contains(word))
}

#[cfg(test)]
mod tests {
    use rw_console::RecordingEntry;

    use super::*;
    use crate::ui::StoreState;

    fn at(time: &str) -> Timestamp {
        time.parse().unwrap()
    }

    fn now(since: Option<&str>, problem: Option<&str>) -> RecordingNow {
        let problem = problem.map(str::to_owned);
        RecordingNow { since: since.map(at), bytes: 3 << 20, problem, by_hand: true }
    }

    fn recorded(length: Option<u64>, is_running: bool) -> Recorded {
        let entry = RecordingEntry {
            pc: [1; 32],
            name: "Amira Khan".into(),
            user: Some("akhan".into()),
            path: "x.mp4".into(),
            what: RecordedAs::Film,
            is_sealed: false,
            began: at("2026-09-14T08:15:00Z").as_millisecond(),
            length,
            bytes: 40 << 20,
        };
        Recorded { id: 1, entry, is_running }
    }

    #[test]
    fn the_edge_of_the_window_says_who_is_recorded() {
        let named = |name: &str, now: RecordingNow| (name.to_owned(), now);
        let running = |name| named(name, now(Some("2026-09-14T08:15:00Z"), None));
        let failed = |name| named(name, now(None, Some("the drive is full")));
        let waiting = |name| named(name, now(None, None));
        for (all, expected) in [
            (vec![], ("", false)),
            (vec![waiting("Leo")], ("Waiting to record Leo", false)),
            (vec![running("Amira"), waiting("Leo")], ("Recording Amira", false)),
            (vec![running("Amira"), running("Leo")], ("Recording 2 screens", false)),
            (vec![running("Amira"), failed("Leo")], ("Can't record Leo", true)),
            (vec![failed("Amira"), failed("Leo")], ("Can't record 2 screens", true)),
        ] {
            let (text, warns) = chip(&all);
            assert_eq!((text.as_str(), warns), expected);
        }

        let say = |all: &[_]| sentence(all, at("2026-09-14T09:00:00Z"), &TimeZone::UTC);
        assert_eq!(say(&[]), "");
        assert_eq!(say(&[running("Amira")]), "Amira is being recorded since 08:15.");
        assert_eq!(
            say(&[running("Amira"), running("Leo"), running("Priya"), waiting("Femi")]),
            "Amira and 2 others are being recorded since 08:15. Femi is recorded as soon as \
             somebody is signed in."
        );
        assert_eq!(say(&[failed("Leo")]), "Leo can't be recorded. The drive is full.");
        assert_eq!(
            say(&[failed("Leo"), failed("Femi")]),
            "Leo and Femi can't be recorded. The first reason: the drive is full."
        );
    }

    #[test]
    fn a_line_tells_everything_about_a_recording() {
        let zone = TimeZone::UTC;
        let today = at("2026-09-14T09:00:00Z");
        let done = row(&recorded(Some(42 * 60_000), false), None, None, false, today, &zone);
        assert_eq!(done.note, "Today 08:15 · 42 minutes · akhan");
        assert_eq!(done.size, "40 MB");
        let running = now(Some("2026-09-14T08:15:00Z"), None);
        let going = row(&recorded(None, true), Some(&running), None, true, today, &zone);
        assert_eq!(going.note, "Today 08:15 · 45 minutes so far · akhan");
        assert_eq!((going.size.as_str(), going.running, going.chosen), ("3.0 MB", true, true));
        let later = at("2026-12-01T09:00:00Z");
        let cut = row(&recorded(None, false), None, Some(&SendState::Waiting), false, later, &zone);
        assert_eq!(cut.note, "14 Sep 2026 08:15 · interrupted · akhan · waiting to be sent");
        assert_eq!((going.stored, cut.stored), (StoreState::None, StoreState::Waiting));
    }

    #[test]
    fn lengths_are_told_as_people_do() {
        let lengths = [1, 35_000, 60_000, 125_000, 3_600_000, 3_900_000, 7_260_000];
        assert_eq!(
            lengths.map(how_long),
            [
                "1 second",
                "35 seconds",
                "1 minute",
                "2 minutes",
                "1 hour",
                "1 hour 5 minutes",
                "2 hours 1 minute"
            ]
        );
    }

    #[test]
    fn a_search_finds_students_and_days() {
        let finds = |search| matches(&recorded(None, false), search, &TimeZone::UTC);
        for search in ["", "amira", "AKHAN", "2026-09-14", "14 sep", "amira monday"] {
            assert!(finds(search), "{search}");
        }
        assert!(!finds("leo") && !finds("amira tuesday") && !finds("2026-09-15"));
    }
}
