//! What the console says about the hardware of its PCs.

use std::collections::HashMap;

use jiff::{Timestamp, tz::TimeZone};
use rw_console::KnownEquipment;
use rw_proto::{ListedPart, Loss, Part, PartChange, PartEvent, PartKind, PublicKey, Standing};
use rw_report::{Cell, Column, Table, Width};

use crate::{
    app::capital,
    ui::{EquipmentRow, PartDeed, PartIcon},
};

const MINUTE: i64 = 60 * 1000;
const GB: u64 = 1 << 30;
/// A PC looks several times a minute. A longer gap means that it was off or asleep.
const A_GAP: i64 = 3 * MINUTE;
/// Others have been here for so long since then. A PC that stays away while everybody has
/// holidays isn't worth a mention.
const LONG_AWAY: i64 = 3 * 24 * 60 * MINUTE;

/// One PC and what it has told.
#[derive(Clone, Debug)]
pub struct Told {
    pub pc: PublicKey,
    /// What the teacher calls it, which is often the student's name.
    pub label: String,
    /// The PC itself, such as "Uma's PC".
    pub pc_name: String,
    /// Its name in Windows.
    pub own_name: String,
    pub is_online: bool,
    pub known: Option<KnownEquipment>,
}

/// What a line in the dialog is about.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub pc: PublicKey,
    pub part: Option<Part>,
    pub view: EquipmentRow,
}

/// Parts that one PC misses and another one has, known by their serial numbers.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Moved {
    /// The part of a PC that is missing there, and the name of the PC that has it now.
    now_in: HashMap<(PublicKey, String), String>,
    /// The part of a PC that has it now, and the name of the PC that misses it.
    from: HashMap<(PublicKey, String), String>,
}

/// Looks for the missing parts of all PCs in all others.
pub fn moved(everyone: &[Told]) -> Moved {
    /// Cheap parts have no number, or all of them have the same.
    fn number(part: &Part) -> Option<(PartKind, &str, &str)> {
        Some((part.kind, part.name.as_str(), part.serial.as_deref()?))
    }
    let parts = || {
        everyone.iter().flat_map(|told| {
            let parts = told.known.iter().flat_map(|known| &known.state.parts);
            parts.map(move |listed| (told, listed))
        })
    };
    let is_missing = |listed: &ListedPart| matches!(listed.standing, Standing::Missing(_));
    let mut missing = HashMap::new();
    for (told, listed) in parts().filter(|(_, listed)| is_missing(listed)) {
        if let Some(number) = number(&listed.part) {
            missing.insert(number, (told, &listed.part));
        }
    }
    let mut moved = Moved::default();
    for (told, listed) in parts().filter(|(_, listed)| !is_missing(listed)) {
        let Some((owner, part)) = number(&listed.part).and_then(|it| missing.get(&it)) else {
            continue;
        };
        if owner.pc != told.pc {
            moved.now_in.insert((owner.pc, part.id.clone()), told.pc_name.clone());
            moved.from.insert((told.pc, listed.part.id.clone()), owner.pc_name.clone());
        }
    }
    moved
}

/// What this PC has that others miss, such as "The 8 GB of memory missing from Uma's PC
/// is in LAB-07 now".
pub fn turned_up(told: &Told, moved: &Moved) -> Option<String> {
    let parts = told.known.iter().flat_map(|known| &known.state.parts);
    let mut found = parts.filter_map(|listed| {
        let owner = moved.from.get(&(told.pc, listed.part.id.clone()))?;
        Some((&listed.part, owner))
    });
    let (part, owner) = found.next()?;
    Some(match found.count() {
        0 => {
            let what = part_in_words(part);
            let what = what.strip_prefix("a ").unwrap_or(&what);
            format!("The {what} missing from {owner} is in {} now", told.pc_name)
        }
        others => {
            format!("{} parts missing from other PCs are in {} now", others + 1, told.pc_name)
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Missing,
    Everything,
    Past,
}

fn icon(kind: PartKind) -> PartIcon {
    match kind {
        PartKind::Pc => PartIcon::Pc,
        PartKind::Board | PartKind::Processor | PartKind::Graphics => PartIcon::Chip,
        PartKind::Memory => PartIcon::Memory,
        PartKind::Drive => PartIcon::Drive,
        PartKind::Optical => PartIcon::Disc,
        PartKind::Network => PartIcon::Network,
        PartKind::Battery => PartIcon::Battery,
        PartKind::Screen => PartIcon::Screen,
        PartKind::Keyboard => PartIcon::Keyboard,
        PartKind::Mouse => PartIcon::Mouse,
        PartKind::Camera => PartIcon::Camera,
        PartKind::Sound => PartIcon::Sound,
        PartKind::Printer => PartIcon::Printer,
        PartKind::Stick => PartIcon::Stick,
        PartKind::Phone => PartIcon::Phone,
        PartKind::Receiver | PartKind::Other => PartIcon::Device,
    }
}

/// Memory is sold in powers of two, and drives in powers of ten.
fn size(part: &Part) -> Option<String> {
    let size = part.size?;
    Some(if part.kind == PartKind::Memory {
        match size / GB {
            0 => format!("{} MB", size >> 20),
            many => format!("{many} GB"),
        }
    } else {
        match size as f64 / 1e9 {
            many if many >= 950.0 => format!("{:.1} TB", many / 1000.0).replace(".0 ", " "),
            many => format!("{many:.0} GB"),
        }
    })
}

/// Such as "8 GB of memory", "a 512 GB drive" or "a mouse".
fn part_in_words(part: &Part) -> String {
    let label = part.kind.label();
    match (part.kind, size(part)) {
        (PartKind::Memory, Some(size)) => format!("{size} of memory"),
        (PartKind::Memory, None) => label.to_owned(),
        (_, Some(size)) => format!("a {size} {label}"),
        (_, None) => format!("a {label}"),
    }
}

/// Such as "8 GB of memory and a mouse", or "3 parts".
fn parts_in_words(parts: &[&Part]) -> String {
    match parts {
        [] => String::new(),
        [one] => part_in_words(one),
        [one, other] => format!("{} and {}", part_in_words(one), part_in_words(other)),
        many => format!("{} parts", many.len()),
    }
}

/// What stands on the desk, where there is little room.
pub fn badge(known: &KnownEquipment) -> String {
    let missing: Vec<_> = known.state.missing().collect();
    match missing.as_slice() {
        [] => String::new(),
        [(part, _)] => format!("{} missing", capital(part.kind.label())),
        many => format!("{} parts missing", many.len()),
    }
}

/// The same on a small desk. A sign for a warning stands beside it.
pub fn small_badge(known: &KnownEquipment) -> String {
    let mut missing = known.state.missing();
    match (missing.next(), missing.count()) {
        (None, _) => String::new(),
        (Some((part, _)), 0) => capital(part.kind.label()),
        (Some(_), others) => format!("{} parts", others + 1),
    }
}

/// The same in the list of what needs attention, and among the facts about a PC.
pub fn missing(known: &KnownEquipment) -> String {
    let parts: Vec<_> = known.state.missing().map(|(part, _)| part).collect();
    capital(&parts_in_words(&parts))
}

/// Such as "today at 10:42", "yesterday at 15:42" or "on 3 Dec 2026 at 15:42".
pub fn moment(ms: i64, now: Timestamp, zone: &TimeZone) -> String {
    let when = Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned_datetime(zone.clone());
    let today = now.to_zoned_datetime(zone.clone()).date();
    let format = if when.date() == today {
        "today at %H:%M"
    } else if today.yesterday().is_ok_and(|yesterday| yesterday == when.date()) {
        "yesterday at %H:%M"
    } else {
        "on %-d %b %Y at %H:%M"
    };
    when.strftime(format).to_string()
}

/// When it was last there, and who may know more about it.
fn last_there(loss: &Loss, now: Timestamp, zone: &TimeZone) -> String {
    let mut words = format!("last there {}", moment(loss.last_seen, now, zone));
    if loss.noticed - loss.last_seen > A_GAP {
        words += &format!(", gone {}", moment(loss.noticed, now, zone));
    }
    words
}

fn who_was_there(loss: &Loss, now: Timestamp, zone: &TimeZone) -> String {
    match &loss.last_user {
        None => "nobody had signed in before".to_owned(),
        Some(user) if loss.last_seen - user.until <= A_GAP => {
            format!("{} was signed in", user.name)
        }
        Some(user) => {
            format!("{} was signed in before, until {}", user.name, moment(user.until, now, zone))
        }
    }
}

/// The alarm, as one line.
pub fn alarm(news: &[(String, Vec<(Part, Loss)>)], now: Timestamp, zone: &TimeZone) -> String {
    match news {
        [] => String::new(),
        [(label, lost)] => {
            let parts: Vec<_> = lost.iter().map(|(part, _)| part).collect();
            let are = match (lost.len(), parts.first().map(|part| part.kind)) {
                (1, _) => "is",
                _ => "are",
            };
            let what = format!("{} {are} missing from {label}", capital(&parts_in_words(&parts)));
            let latest = lost.iter().map(|(_, loss)| loss).max_by_key(|loss| loss.last_seen);
            match latest {
                Some(loss) => format!(
                    "{what}: {}. {}.",
                    last_there(loss, now, zone),
                    capital_unless_name(&who_was_there(loss, now, zone))
                ),
                None => what,
            }
        }
        many => {
            let parts: usize = many.iter().map(|(_, lost)| lost.len()).sum();
            format!("{parts} parts are missing from {} PCs.", many.len())
        }
    }
}

/// The name of an account stays as it is written.
fn capital_unless_name(sentence: &str) -> String {
    if sentence.starts_with("nobody") { capital(sentence) } else { sentence.to_owned() }
}

fn detail(part: &Part) -> String {
    let kind = capital(part.kind.label());
    let pieces = [Some(kind), size(part), part.place.clone()];
    pieces.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

fn view(told: &Told, part: &Part) -> EquipmentRow {
    EquipmentRow {
        icon: icon(part.kind),
        name: part.name.as_str().into(),
        detail: detail(part).into(),
        pc: told.label.as_str().into(),
        serial: part.serial.clone().unwrap_or_default().into(),
        ready: told.is_online,
        ..EquipmentRow::default()
    }
}

fn listed(
    told: &Told,
    listed: &ListedPart,
    moved: &Moved,
    now: Timestamp,
    zone: &TimeZone,
) -> Line {
    let ListedPart { part, standing } = listed;
    let place = (told.pc, part.id.clone());
    let heard = told.known.as_ref().map_or(0, |known| known.heard);
    let mut view = view(told, part);
    let owner = moved.from.get(&place).map(|owner| format!("Missing from {owner}"));
    let (state, note, deed) = match standing {
        // Its new PC may have taken it for one of its own.
        Standing::Here if owner.is_some() => {
            ("There".to_owned(), owner.unwrap_or_default(), PartDeed::None)
        }
        Standing::Here if told.is_online => ("There".to_owned(), String::new(), PartDeed::None),
        Standing::Here => {
            ("There".to_owned(), format!("Seen {}", moment(heard, now, zone)), PartDeed::None)
        }
        Standing::Extra if part.kind.is_personal() => {
            ("Plugged in".to_owned(), "Doesn't belong to the PC".to_owned(), PartDeed::None)
        }
        Standing::Extra => {
            let note = owner.unwrap_or_else(|| "Not on the PC's list yet".to_owned());
            ("New here".to_owned(), note, PartDeed::Add)
        }
        Standing::Missing(loss) => {
            view.missing = true;
            let note =
                format!("{}, {}", last_there(loss, now, zone), who_was_there(loss, now, zone));
            let state = match moved.now_in.get(&place) {
                Some(elsewhere) => format!("Now in {elsewhere}"),
                None => "Missing".to_owned(),
            };
            (state, capital(&note), PartDeed::Remove)
        }
    };
    (view.state, view.note, view.deed) = (state.into(), note.into(), deed);
    Line { pc: told.pc, part: Some(part.clone()), view }
}

fn happened(told: &Told, change: &PartChange, now: Timestamp, zone: &TimeZone) -> Line {
    let mut view = view(told, &change.part);
    let at = moment(change.at, now, zone);
    let (state, note) = match &change.event {
        PartEvent::Lost(loss) => {
            view.missing = true;
            let note =
                format!("{}, {}", last_there(loss, now, zone), who_was_there(loss, now, zone));
            ("Went missing", capital(&note))
        }
        PartEvent::Returned => ("Came back", capital(&at)),
        PartEvent::Appeared => ("New here", capital(&at)),
        PartEvent::Added { by } => ("Added to the list", format!("{}, by {by}", capital(&at))),
        PartEvent::Removed { by } => ("Taken off the list", format!("{}, by {by}", capital(&at))),
    };
    (view.state, view.note) = (state.into(), note.into());
    Line { pc: told.pc, part: Some(change.part.clone()), view }
}

/// PCs that haven't come for days while others have. Perhaps the whole PC has gone.
fn away_for_long<'a>(all: &'a [Told]) -> impl Iterator<Item = (&'a Told, i64)> {
    let heard = |told: &Told| told.known.as_ref().map(|known| known.heard);
    let latest = all.iter().filter_map(heard).max().unwrap_or_default();
    all.iter().filter_map(move |told| {
        let heard = heard(told)?;
        (!told.is_online && latest - heard >= LONG_AWAY).then_some((told, heard))
    })
}

/// The lines of the dialog.
pub fn lines(
    all: &[Told],
    moved: &Moved,
    page: Page,
    search: &str,
    now: Timestamp,
    zone: &TimeZone,
) -> Vec<Line> {
    let known = || all.iter().filter_map(|told| Some((told, told.known.as_ref()?)));
    let mut lines: Vec<Line> = match page {
        Page::Missing => {
            let is_missing = |it: &&ListedPart| matches!(it.standing, Standing::Missing(_));
            let parts = known().flat_map(|(told, known)| {
                let missing = known.state.parts.iter().filter(is_missing);
                missing.map(move |it| listed(told, it, moved, now, zone))
            });
            let whole = away_for_long(all).map(|(told, heard)| Line {
                pc: told.pc,
                part: None,
                view: EquipmentRow {
                    icon: PartIcon::Pc,
                    name: "The whole PC".into(),
                    detail: told.own_name.as_str().into(),
                    pc: told.label.as_str().into(),
                    state: "Not seen for days".into(),
                    note: format!("Last connected {}", moment(heard, now, zone)).into(),
                    ..EquipmentRow::default()
                },
            });
            parts.chain(whole).collect()
        }
        Page::Everything => known()
            .flat_map(|(told, known)| {
                known.state.parts.iter().map(move |it| listed(told, it, moved, now, zone))
            })
            .collect(),
        Page::Past => {
            let mut changes: Vec<_> = known()
                .flat_map(|(told, known)| known.state.changes.iter().map(move |it| (told, it)))
                .collect();
            changes.sort_by_key(|(_, change)| std::cmp::Reverse(change.at));
            changes.into_iter().map(|(told, change)| happened(told, change, now, zone)).collect()
        }
    };
    let wanted: Vec<_> = search.split_whitespace().map(str::to_lowercase).collect();
    lines.retain(|line| {
        let EquipmentRow { name, detail, pc, serial, state, note, .. } = &line.view;
        let text = format!("{name} {detail} {pc} {serial} {state} {note}").to_lowercase();
        wanted.iter().all(|word| text.contains(word))
    });
    lines
}

/// How things stand, in a sentence or two.
pub fn summary(all: &[Told]) -> String {
    let known: Vec<_> = all.iter().filter_map(|told| told.known.as_ref()).collect();
    let count = |is_it: fn(&Standing) -> bool| {
        let parts = known.iter().flat_map(|known| &known.state.parts);
        parts.filter(|it| is_it(&it.standing)).count()
    };
    let missing = count(|standing| matches!(standing, Standing::Missing(_)));
    let here = count(|standing| *standing == Standing::Here);
    let mut words = match missing {
        0 => "Nothing is missing.".to_owned(),
        1 => "1 part is missing.".to_owned(),
        many => format!("{many} parts are missing."),
    };
    words += &match (known.len(), here) {
        (0, _) => String::new(),
        (1, here) => format!(" {here} parts are in their place."),
        (pcs, here) => format!(" {here} parts are in their place on {pcs} PCs."),
    };
    match all.len() - known.len() {
        0 => {}
        1 => words += " 1 PC hasn't told yet what it has.",
        many => words += &format!(" {many} PCs haven't told yet what they have."),
    }
    words
}

/// Why the lists can't be relied on, if a PC says so.
pub fn problem(all: &[Told]) -> Option<String> {
    all.iter().find_map(|told| {
        let problem = told.known.as_ref()?.state.problem.as_ref()?;
        Some(format!("{}: {problem}", told.pc_name))
    })
}

/// PCs whose list is out of date, as long as they can be told.
pub fn out_of_date(all: &[Told]) -> Vec<&Told> {
    let is_different = |it: &ListedPart| match it.standing {
        Standing::Here => false,
        Standing::Missing(_) => true,
        Standing::Extra => !it.part.kind.is_personal(),
    };
    let differs = |told: &&Told| {
        told.is_online
            && told.known.as_ref().is_some_and(|known| known.state.parts.iter().any(is_different))
    };
    all.iter().filter(differs).collect()
}

/// Asks before the lists of these PCs follow what is there now.
pub fn question(out_of_date: &[&Told]) -> String {
    let parts = || {
        let known = out_of_date.iter().filter_map(|told| told.known.as_ref());
        known.flat_map(|known| &known.state.parts)
    };
    let missing = parts().filter(|it| matches!(it.standing, Standing::Missing(_))).count();
    let is_new = |it: &&ListedPart| it.standing == Standing::Extra && !it.part.kind.is_personal();
    let new = parts().filter(is_new).count();
    let count = |count: usize, what: &str| match count {
        1 => format!("1 {what} part"),
        many => format!("{many} {what} parts"),
    };
    let changes = match (missing, new) {
        (0, 0) => return String::new(),
        (missing, 0) => format!("Take {} off the list", count(missing, "missing")),
        (0, new) => format!("Add {} to the list", count(new, "new")),
        (missing, new) => {
            format!("Take {} off the list and add {}", count(missing, "missing"), count(new, "new"))
        }
    };
    match out_of_date {
        [only] => format!("{changes} of {}?", only.pc_name),
        many => format!("{changes}, on {} PCs?", many.len()),
    }
}

/// Everything in a table, for the school's records or for the police.
pub fn table(all: &[Told]) -> Table {
    let column = |title, width| Column { title, width };
    let text = |text: &str| Cell::Text(text.to_owned());
    let at = |ms: Option<i64>| match ms.and_then(|ms| Timestamp::from_millisecond(ms).ok()) {
        Some(at) => Cell::Moment(at),
        None => Cell::Text(String::new()),
    };
    let mut rows = Vec::new();
    for told in all {
        let Some(known) = &told.known else { continue };
        for ListedPart { part, standing } in &known.state.parts {
            let loss = match standing {
                Standing::Missing(loss) => Some(loss),
                Standing::Here | Standing::Extra => None,
            };
            let state = match standing {
                Standing::Here => "There",
                Standing::Extra => "Not on the list",
                Standing::Missing(_) => "Missing",
            };
            let last_user = loss.and_then(|loss| loss.last_user.as_ref());
            rows.push(vec![
                text(&told.own_name),
                text(&told.label),
                text(&capital(part.kind.label())),
                text(&part.name),
                text(part.serial.as_deref().unwrap_or_default()),
                text(&size(part).unwrap_or_default()),
                text(part.place.as_deref().unwrap_or_default()),
                text(state),
                at(Some(loss.map_or(known.heard, |loss| loss.last_seen))),
                at(loss.map(|loss| loss.noticed)),
                text(last_user.map_or("", |user| &user.name)),
            ]);
        }
    }
    let columns = vec![
        column("PC", Width::Name),
        column("Name", Width::Name),
        column("Kind", Width::Name),
        column("Part", Width::Wide),
        column("Serial number", Width::Name),
        column("Size", Width::Small),
        column("Place", Width::Small),
        column("State", Width::Name),
        column("Last there", Width::Medium),
        column("Noticed", Width::Medium),
        column("Last signed in", Width::Name),
    ];
    Table { columns, rows, measure: 0 }
}

#[cfg(test)]
mod tests {
    use rw_proto::{EquipmentState, LastUser};

    use super::*;

    const HOUR: i64 = 60 * MINUTE;

    fn now() -> Timestamp {
        "2026-12-29T08:31:00Z".parse().unwrap()
    }

    fn ago(ms: i64) -> i64 {
        now().as_millisecond() - ms
    }

    fn part(kind: PartKind, name: &str, size: Option<u64>) -> Part {
        let id = format!("test:{name}");
        Part { kind, id, name: name.into(), serial: None, place: None, size }
    }

    fn memory() -> Part {
        Part {
            serial: Some("H8A104729".into()),
            place: Some("DIMM B1".into()),
            ..part(PartKind::Memory, "Halden DDR4-3200", Some(8 * GB))
        }
    }

    fn overnight() -> Loss {
        // Yesterday at 15:42.
        let last_seen = ago(16 * HOUR + 49 * MINUTE);
        let last_user = Some(LastUser { name: "uma.berg".into(), until: last_seen });
        Loss { last_seen, noticed: ago(0), last_user }
    }

    fn told(id: u8, parts: Vec<ListedPart>, heard: i64) -> Told {
        let state = EquipmentState { since: Some(1), parts, ..EquipmentState::default() };
        Told {
            pc: PublicKey([id; 32]),
            label: format!("LAB-{id:02}"),
            pc_name: format!("LAB-{id:02}"),
            own_name: format!("PC-{id:02}"),
            is_online: heard == ago(0),
            known: Some(KnownEquipment { heard, state }),
        }
    }

    fn listed_part(part: Part, standing: Standing) -> ListedPart {
        ListedPart { part, standing }
    }

    #[test]
    fn the_alarm_says_what_where_when_and_who() {
        let zone = TimeZone::UTC;
        let news = |lost: Vec<(Part, Loss)>| vec![("LAB-21".to_owned(), lost)];
        assert_eq!(
            alarm(&news(vec![(memory(), overnight())]), now(), &zone),
            "8 GB of memory is missing from LAB-21: last there yesterday at 15:42, gone today at \
             08:31. uma.berg was signed in."
        );
        let mouse = part(PartKind::Mouse, "Tapwell M10", None);
        let last_user = Some(LastUser { name: "ben".into(), until: ago(2 * HOUR) });
        let loss = Loss { last_seen: ago(MINUTE), noticed: ago(0), last_user };
        assert_eq!(
            alarm(&news(vec![(mouse.clone(), loss.clone())]), now(), &zone),
            "A mouse is missing from LAB-21: last there today at 08:30. ben was signed in before, \
             until today at 06:31."
        );
        let both = vec![(mouse.clone(), loss.clone()), (memory(), overnight())];
        let words = alarm(&news(both.clone()), now(), &zone);
        assert!(words.starts_with("A mouse and 8 GB of memory are missing from LAB-21"), "{words}");
        let two_pcs = [("LAB-21".to_owned(), both), ("LAB-22".to_owned(), vec![(mouse, loss)])];
        assert_eq!(alarm(&two_pcs, now(), &zone), "3 parts are missing from 2 PCs.");
    }

    #[test]
    fn sizes_are_the_ones_on_the_box() {
        let size = |kind, bytes| size(&part(kind, "", Some(bytes))).unwrap();
        assert_eq!(size(PartKind::Memory, 16 * GB), "16 GB");
        assert_eq!(size(PartKind::Memory, GB / 2), "512 MB");
        assert_eq!(size(PartKind::Drive, 512_110_190_592), "512 GB");
        assert_eq!(size(PartKind::Drive, 1_000_204_886_016), "1 TB");
        assert_eq!(size(PartKind::Drive, 1_920_383_410_176), "1.9 TB");
    }

    #[test]
    fn missing_parts_come_with_their_pc_and_can_be_found_by_number() {
        let there = listed_part(part(PartKind::Mouse, "Tapwell M10", None), Standing::Here);
        let gone = listed_part(memory(), Standing::Missing(overnight()));
        let all = [told(1, vec![there.clone()], ago(0)), told(2, vec![there, gone], ago(0))];
        let moved = Moved::default();
        let lines = |page, search| lines(&all, &moved, page, search, now(), &TimeZone::UTC);
        let missing = lines(Page::Missing, "");
        assert_eq!(missing.len(), 1);
        let view = &missing[0].view;
        assert_eq!((view.pc.as_str(), view.state.as_str()), ("LAB-02", "Missing"));
        assert_eq!(view.detail, "Memory, 8 GB, DIMM B1");
        assert_eq!(
            view.note,
            "Last there yesterday at 15:42, gone today at 08:31, uma.berg was signed in"
        );
        assert!(view.missing && view.ready && view.deed == PartDeed::Remove);
        assert_eq!(lines(Page::Everything, "").len(), 3);
        assert_eq!(lines(Page::Everything, "h8a104729").len(), 1);
        assert_eq!(lines(Page::Everything, "lab-01 mouse").len(), 1);
        assert!(lines(Page::Everything, "nothing").is_empty());
        assert_eq!(summary(&all), "1 part is missing. 2 parts are in their place on 2 PCs.");
        assert_eq!(badge(all[1].known.as_ref().unwrap()), "Memory missing");
        assert_eq!(small_badge(all[1].known.as_ref().unwrap()), "Memory");
        assert_eq!(badge(all[0].known.as_ref().unwrap()), "");
    }

    #[test]
    fn a_part_that_turns_up_in_another_pc_is_known_by_its_number() {
        let nameless = || part(PartKind::Mouse, "Tapwell M10", None);
        let elsewhere = Part { id: "memory:elsewhere".into(), ..memory() };
        let gone = |part| listed_part(part, Standing::Missing(overnight()));
        let all = [
            told(1, vec![gone(memory()), gone(nameless())], ago(0)),
            told(2, vec![listed_part(elsewhere, Standing::Extra)], ago(0)),
            // Every mouse of this kind is like the other.
            told(3, vec![listed_part(nameless(), Standing::Here)], ago(0)),
        ];
        let moved = moved(&all);
        let states = |page| {
            let lines = lines(&all, &moved, page, "", now(), &TimeZone::UTC);
            let words = |line: Line| (line.view.state.to_string(), line.view.note.to_string());
            lines.into_iter().map(words).collect::<Vec<_>>()
        };
        let missing = states(Page::Missing);
        assert_eq!((missing[0].0.as_str(), missing[1].0.as_str()), ("Now in LAB-02", "Missing"));
        let new = ("New here".to_owned(), "Missing from LAB-01".to_owned());
        assert_eq!(states(Page::Everything)[2], new);
        assert_eq!(
            turned_up(&all[1], &moved).as_deref(),
            Some("The 8 GB of memory missing from LAB-01 is in LAB-02 now")
        );
        assert_eq!((turned_up(&all[0], &moved), turned_up(&all[2], &moved)), (None, None));
    }

    #[test]
    fn a_pc_that_stays_away_alone_may_have_gone_as_a_whole() {
        let day = 24 * HOUR;
        let mut all = vec![
            told(1, Vec::new(), ago(0)),
            told(2, Vec::new(), ago(2 * day)),
            told(3, Vec::new(), ago(9 * day)),
        ];
        let away = |all: &[Told]| {
            let lines = lines(all, &Moved::default(), Page::Missing, "", now(), &TimeZone::UTC);
            lines.into_iter().map(|line| line.view.pc.to_string()).collect::<Vec<_>>()
        };
        assert_eq!(away(&all), ["LAB-03"]);
        // Everybody had holidays.
        all.remove(0);
        all[0] = told(2, Vec::new(), ago(8 * day));
        assert!(away(&all).is_empty());
    }

    #[test]
    fn nothing_is_put_right_without_saying_what_changes() {
        let new = |kind| listed_part(part(kind, "new", None), Standing::Extra);
        let gone = || listed_part(memory(), Standing::Missing(overnight()));
        let ask = |all: &[Told]| question(&out_of_date(all));
        let both = told(1, vec![gone(), new(PartKind::Memory), new(PartKind::Stick)], ago(0));
        assert_eq!(
            ask(std::slice::from_ref(&both)),
            "Take 1 missing part off the list and add 1 new part of LAB-01?"
        );
        let other = told(2, vec![new(PartKind::Mouse), new(PartKind::Camera)], ago(0));
        assert_eq!(ask(std::slice::from_ref(&other)), "Add 2 new parts to the list of LAB-02?");
        assert_eq!(
            ask(&[both, other]),
            "Take 1 missing part off the list and add 3 new parts, on 2 PCs?"
        );
        // One that is off can't be told, and whose stick it is doesn't matter.
        let off = told(3, vec![gone()], ago(HOUR));
        let stick = told(4, vec![new(PartKind::Stick)], ago(0));
        assert_eq!(ask(&[off, stick]), "");
    }

    #[test]
    fn the_table_has_everything_for_the_police() {
        let all = [told(2, vec![listed_part(memory(), Standing::Missing(overnight()))], ago(0))];
        let table = table(&all);
        assert!(table.rows.iter().all(|row| row.len() == table.columns.len()));
        let words: Vec<_> =
            table.rows[0].iter().map(|cell| cell.in_words(&TimeZone::UTC)).collect();
        assert_eq!(
            words,
            [
                "PC-02",
                "LAB-02",
                "Memory",
                "Halden DDR4-3200",
                "H8A104729",
                "8 GB",
                "DIMM B1",
                "Missing",
                "28 Dec 2026, 15:42",
                "29 Dec 2026, 08:31",
                "uma.berg",
            ]
        );
    }
}
