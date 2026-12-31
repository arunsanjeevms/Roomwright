//! What the console says about the reports of its PCs.

use std::collections::{BTreeMap, HashMap};

use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};
use rw_proto::{
    Account, Connection, ConnectionKind, Day, HardwareAddress, Membership, SystemReport, Volume,
};
use rw_report::{Cell, Column, Table, Width};

use crate::{
    app::list,
    ui::{SystemCell, SystemRow},
};

const GB: f64 = (1u64 << 30) as f64;
const MB: f64 = (1u64 << 20) as f64;
/// Beyond this many names, a number says more.
const MOST_NAMES: usize = 6;
const NOT_READABLE: &str = "Can't be read. It may be locked.";

/// One PC and what it has answered.
#[derive(Clone, Debug)]
pub struct Told {
    /// What the teacher calls it, which is often the student's name.
    pub label: String,
    /// `None` while it hasn't answered yet, and why it didn't if something went wrong.
    pub answer: Option<Result<Box<SystemReport>, String>>,
}

impl Told {
    pub fn report(&self) -> Option<&SystemReport> {
        self.answer.as_ref()?.as_ref().ok().map(|report| &**report)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Overview,
    Programs,
    Network,
    Accounts,
}

/// What to show in the dialog.
#[derive(Clone, Debug, Default)]
pub struct View {
    /// Above the columns, or nothing where each line says what it is about.
    pub titles: Vec<&'static str>,
    pub widths: Vec<f32>,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub heading: String,
    pub cells: Vec<SystemCell>,
}

impl Line {
    fn heading(text: impl Into<String>) -> Self {
        Self { heading: text.into(), cells: Vec::new() }
    }

    /// What something is called, and what is known about it.
    fn fact(name: &str, value: impl Into<String>) -> Self {
        Self { heading: String::new(), cells: vec![cell(name, ""), cell(value, "")] }
    }

    /// Nothing about what nobody knows.
    fn known(name: &str, value: String) -> Option<Self> {
        (!value.is_empty()).then(|| Self::fact(name, value))
    }

    fn of(cells: impl Into<Vec<SystemCell>>) -> Self {
        Self { heading: String::new(), cells: cells.into() }
    }

    fn has(&self, search: &str) -> bool {
        let has = |text: &str| text.to_lowercase().contains(search);
        self.cells.iter().any(|cell| has(&cell.text) || has(&cell.note))
    }

    pub fn row(&self) -> SystemRow {
        let texts = self.cells.iter().flat_map(|cell| [&cell.text, &cell.note]);
        let texts: Vec<_> = texts.map(|text| text.as_str()).filter(|t| !t.is_empty()).collect();
        let label = if self.heading.is_empty() { texts.join(", ") } else { self.heading.clone() };
        SystemRow {
            heading: self.heading.as_str().into(),
            tall: self.cells.iter().any(|cell| !cell.note.is_empty() || cell.used >= 0.0),
            cells: list(self.cells.clone()),
            label: label.into(),
        }
    }
}

fn cell(text: impl Into<String>, note: impl Into<String>) -> SystemCell {
    let (text, note) = (text.into(), note.into());
    SystemCell { text: text.into(), note: note.into(), used: -1.0, warn: false }
}

/// What is known about the PCs besides their reports.
pub struct Around<'a> {
    pub now: Timestamp,
    pub zone: &'a TimeZone,
    /// The names of all PCs, by their network cards.
    pub cards: &'a HashMap<HardwareAddress, String>,
}

/// One PC is shown in detail, and several side by side. `search` leaves out whatever
/// doesn't have this in it.
pub fn view(told: &[Told], page: Page, search: &str, around: &Around<'_>) -> View {
    let answered: Vec<_> =
        told.iter().filter_map(|told| Some((told.label.as_str(), told.report()?))).collect();
    let mut view = match (page, told, answered.as_slice()) {
        (_, _, []) => View::default(),
        (Page::Overview, [_], [(_, report)]) => overview_of_one(report, around),
        (Page::Overview, _, several) => overview(several, around),
        (Page::Programs, [_], [(_, report)]) => programs_of_one(report),
        (Page::Programs, _, several) => programs(several),
        (Page::Network, [_], [(_, report)]) => network_of_one(report, around),
        (Page::Network, _, several) => network(several),
        (Page::Accounts, only, several) => accounts(several, only.len() == 1, around),
    };
    let search = search.trim().to_lowercase();
    if !search.is_empty() {
        keep_matching(&mut view.lines, &search);
    }
    view
}

/// A heading stays with whatever is left below it.
fn keep_matching(lines: &mut Vec<Line>, search: &str) {
    let mut kept: Vec<Line> = Vec::new();
    for line in lines.drain(..) {
        if line.heading.is_empty() && !line.has(search) {
            continue;
        }
        if !line.heading.is_empty() && kept.last().is_some_and(|last| !last.heading.is_empty()) {
            kept.pop();
        }
        kept.push(line);
    }
    if kept.last().is_some_and(|last| !last.heading.is_empty()) {
        kept.pop();
    }
    *lines = kept;
}

fn overview_of_one(report: &SystemReport, around: &Around<'_>) -> View {
    let (computer, windows) = (&report.computer, &report.windows);
    let mut lines = vec![Line::heading("Computer")];
    lines.extend(Line::known("Name", computer.name.clone()));
    lines.extend(Line::known("Model", computer.model.clone()));
    lines.extend(Line::known("Serial number", computer.serial.clone().unwrap_or_default()));
    let threads = format!("{}, {} threads", computer.processor, computer.threads);
    lines.extend(Line::known("Processor", threads.trim_start_matches(", ").to_owned()));
    lines.extend(Line::known(
        "Memory",
        format!("{}, {} free", size(computer.memory), size(computer.memory_free)),
    ));
    let from = computer.firmware_from.map(|day| format!(" from {}", day_in_words(day)));
    let firmware = computer.firmware.clone().unwrap_or_default();
    lines.extend(Line::known(
        "Firmware",
        format!("{firmware}{}", from.unwrap_or_default()).trim().to_owned(),
    ));
    lines.push(Line::heading("Drives"));
    for volume in &report.volumes {
        let kind = if volume.removable { "removable" } else { "" };
        let about = [volume.format.as_str(), kind].into_iter().filter(|text| !text.is_empty());
        let about = about.collect::<Vec<_>>().join(", ");
        let name = cell(format!("{} {}", volume.letter, volume.label).trim(), about);
        let mut room = room(volume);
        if room.warn {
            let (free, all) = (size(volume.free), size(volume.size));
            room.text = format!("Only {free} free of {all}").into();
        }
        lines.push(Line::of([name, room]));
    }
    lines.push(Line::heading("Windows"));
    lines.extend(Line::known("Edition", windows.name.clone()));
    lines.extend(Line::known("Version", version(report)));
    lines.extend(Line::known(
        "Installed",
        windows.installed.map(|at| date_of(at, around)).unwrap_or_default(),
    ));
    lines.extend(Line::known(
        "Running since",
        windows.started.map(|at| moment(at, around)).unwrap_or_default(),
    ));
    lines.extend(Line::known("Belongs to", belongs_to(report)));
    View { titles: Vec::new(), widths: vec![1.0, 3.0], lines }
}

fn version(report: &SystemReport) -> String {
    let (version, build) = (&report.windows.version, &report.windows.build);
    match (version.is_empty(), build.is_empty()) {
        (false, false) => format!("{version}, build {build}"),
        (false, true) => version.clone(),
        (true, false) => format!("Build {build}"),
        (true, true) => String::new(),
    }
}

fn belongs_to(report: &SystemReport) -> String {
    match &report.windows.belongs_to {
        Some(Membership::Domain(name)) => format!("The domain {name}"),
        Some(Membership::Workgroup(name)) => format!("The workgroup {name}"),
        None => String::new(),
    }
}

/// How much is left on a drive, with a bar.
fn room(volume: &Volume) -> SystemCell {
    if volume.size == 0 {
        return cell(NOT_READABLE, "");
    }
    let is_full = is_nearly_full(volume);
    let (free, all) = (size(volume.free), size(volume.size));
    SystemCell {
        text: if is_full { format!("only {free} free") } else { format!("{free} free of {all}") }
            .into(),
        used: 1.0 - volume.free as f32 / volume.size as f32,
        warn: is_full,
        note: "".into(),
    }
}

/// From here on, Windows paints it red as well.
fn is_nearly_full(volume: &Volume) -> bool {
    volume.size > 0 && volume.free < volume.size / 10
}

/// The drive with the smallest share left is the one that matters.
fn fullest(report: &SystemReport) -> Option<&Volume> {
    let share = |volume: &&Volume| volume.free as f64 / volume.size as f64;
    let own = report.volumes.iter().filter(|volume| !volume.removable && volume.size > 0);
    own.min_by(|one, other| share(one).total_cmp(&share(other)))
}

fn overview(reports: &[(&str, &SystemReport)], around: &Around<'_>) -> View {
    let line = |(label, report): &(&str, &SystemReport)| {
        let computer = &report.computer;
        let own_name = if computer.name == *label { "" } else { &computer.name };
        let drive = fullest(report).map_or_else(SystemCell::default, |volume| {
            let room = room(volume);
            SystemCell { text: format!("{} {}", volume.letter, room.text).into(), ..room }
        });
        Line::of([
            cell(*label, own_name),
            cell(computer.model.as_str(), computer.processor.as_str()),
            cell(report.windows.name.as_str(), version(report)),
            cell(size(computer.memory), format!("{} free", size(computer.memory_free))),
            drive,
            cell(report.windows.started.map(|at| moment(at, around)).unwrap_or_default(), ""),
        ])
    };
    View {
        titles: vec!["PC", "Computer", "Windows", "Memory", "Fullest drive", "Running since"],
        widths: vec![3.0, 5.0, 4.5, 2.2, 5.5, 3.0],
        lines: reports.iter().map(line).collect(),
    }
}

fn programs_of_one(report: &SystemReport) -> View {
    let lines = report.programs.iter().map(|program| {
        let whose = if program.for_one_user { "Only for one user" } else { "" };
        Line::of([
            cell(program.name.as_str(), program.publisher.as_str()),
            cell(program.version.as_str(), ""),
            cell(program.installed.map(day_in_words).unwrap_or_default(), whose),
        ])
    });
    View {
        titles: vec!["Program", "Version", "Installed"],
        widths: vec![5.0, 2.5, 2.5],
        lines: lines.collect(),
    }
}

/// Which programs there are, and on which PCs. That shows what is missing somewhere, and
/// what only one PC has.
fn programs(reports: &[(&str, &SystemReport)]) -> View {
    /// The publisher, and which PCs have which version.
    type On<'a> = (&'a str, Vec<(usize, &'a str)>);
    let mut found: BTreeMap<(String, &str), On<'_>> = BTreeMap::new();
    for (number, (_, report)) in reports.iter().enumerate() {
        for program in &report.programs {
            let key = (program.name.to_lowercase(), program.name.as_str());
            let (_, on) = found.entry(key).or_insert_with(|| (&program.publisher, Vec::new()));
            on.push((number, &program.version));
        }
    }
    let all = reports.len();
    let lines = found.into_iter().map(|((_, name), (publisher, on))| {
        let mut versions: Vec<_> =
            on.iter().map(|(_, version)| *version).filter(|version| !version.is_empty()).collect();
        versions.sort_unstable();
        versions.dedup();
        let version = match versions.as_slice() {
            [] => cell("", ""),
            [only] => cell(*only, ""),
            [first, .., last] => {
                cell(format!("{} versions", versions.len()), format!("{first} to {last}"))
            }
        };
        let mut have = vec![false; all];
        on.iter().for_each(|(number, _)| have[*number] = true);
        let names = |wanted: bool| -> Vec<&str> {
            let which = reports.iter().zip(&have).filter(|(_, has)| **has == wanted);
            which.map(|((label, _), _)| *label).collect()
        };
        let (with, without) = (names(true), names(false));
        let which = match (with.len(), without.len()) {
            (_, 0) => cell(if all == 2 { "Both PCs".into() } else { format!("All {all} PCs") }, ""),
            (some, none) if some <= none => cell(count(some), some_names("Only", &with)),
            (some, _) => cell(count(some), some_names("Not on", &without)),
        };
        Line::of([cell(name, publisher), version, which])
    });
    View {
        titles: vec!["Program", "Version", "Where"],
        widths: vec![5.0, 2.5, 5.0],
        lines: lines.collect(),
    }
}

fn count(pcs: usize) -> String {
    if pcs == 1 { "1 PC".into() } else { format!("{pcs} PCs") }
}

fn some_names(start: &str, names: &[&str]) -> String {
    match names.len() {
        0..=MOST_NAMES => format!("{start} {}", names.join(", ")),
        many => {
            let shown = names[..MOST_NAMES - 1].join(", ");
            format!("{start} {shown} and {} others", many - (MOST_NAMES - 1))
        }
    }
}

fn network_of_one(report: &SystemReport, around: &Around<'_>) -> View {
    let mut lines = Vec::new();
    for connection in &report.connections {
        let state = if connection.is_up { "connected" } else { "not connected" };
        lines.push(Line::heading(format!("{}, {state}", connection.name)));
        lines.extend(Line::known("Card", connection.device.clone()));
        lines.extend(Line::known("Hardware address", hardware(connection)));
        if connection.is_up {
            lines.extend(Line::known("Speed", connection.speed.map(speed).unwrap_or_default()));
            lines.extend(Line::known("Addresses", connection.addresses.join(", ")));
            lines.extend(Line::known("Gateway", connection.gateways.join(", ")));
            lines.extend(Line::known("Name servers", connection.name_servers.join(", ")));
            let given = if connection.automatic { "The network gives them out" } else { "By hand" };
            lines.extend(Line::known("How addresses are set", given.to_owned()));
        }
    }
    let Some(people) = &report.people else {
        return View { titles: Vec::new(), widths: vec![1.0, 3.0], lines };
    };
    if !people.wireless.is_empty() {
        lines.push(Line::heading("Wireless networks that it knows"));
    }
    for network in &people.wireless {
        let last = network.last_used.map(|day| format!("Last used {}", day_in_words(day)));
        lines.push(Line::fact(&network.name, last.unwrap_or_default()));
    }
    if !people.neighbours.is_empty() {
        lines.push(Line::heading("What it has talked to in its own network"));
    }
    for neighbour in &people.neighbours {
        let name = around.cards.get(&neighbour.hardware).map_or("", |name| name);
        let hardware = neighbour.hardware.to_string();
        let what = if name.is_empty() { hardware } else { format!("{name} ({hardware})") };
        lines.push(Line::fact(&neighbour.address, what));
    }
    View { titles: Vec::new(), widths: vec![1.0, 3.0], lines }
}

fn hardware(connection: &Connection) -> String {
    connection.hardware.map(|address| address.to_string()).unwrap_or_default()
}

fn speed(bits: u64) -> String {
    let megabits = bits as f64 / 1e6;
    if megabits >= 1000.0 {
        format!("{} Gbit/s", rounded(megabits / 1000.0))
    } else {
        format!("{megabits:.0} Mbit/s")
    }
}

fn network(reports: &[(&str, &SystemReport)]) -> View {
    let lines = reports.iter().flat_map(|(label, report)| {
        let up = report.connections.iter().filter(|connection| connection.is_up);
        up.map(move |connection| {
            Line::of([
                cell(*label, ""),
                cell(connection.name.as_str(), connection.device.as_str()),
                cell(
                    connection.addresses.join(", "),
                    connection.speed.map(speed).unwrap_or_default(),
                ),
                cell(hardware(connection), ""),
                cell(connection.gateways.join(", "), {
                    let servers = connection.name_servers.join(", ");
                    if servers.is_empty() { servers } else { format!("Names from {servers}") }
                }),
            ])
        })
    });
    View {
        titles: vec!["PC", "Connection", "Address", "Hardware address", "Gateway"],
        widths: vec![3.0, 5.0, 4.0, 3.2, 4.5],
        lines: lines.collect(),
    }
}

fn accounts(reports: &[(&str, &SystemReport)], only_one: bool, around: &Around<'_>) -> View {
    let mut lines = Vec::new();
    for (label, report) in reports {
        for account in report.people.iter().flat_map(|people| &people.accounts) {
            let mut cells = vec![
                cell(account.name.as_str(), account.full_name.as_str()),
                cell(kind_of(account), ""),
                cell(account.last_sign_in.map(|at| moment(at, around)).unwrap_or_default(), ""),
            ];
            if !only_one {
                cells.insert(0, cell(*label, ""));
            }
            lines.push(Line { heading: String::new(), cells });
        }
    }
    let (mut titles, mut widths) =
        (vec!["Account", "Rights", "Last signed in"], vec![4.0, 4.0, 3.0]);
    if !only_one {
        titles.insert(0, "PC");
        widths.insert(0, 3.0);
    }
    View { titles, widths, lines }
}

fn kind_of(account: &Account) -> String {
    let rights = if account.is_admin { "Administrator" } else { "Standard" };
    if account.is_off { format!("{rights}, switched off") } else { rights.to_owned() }
}

/// Such as "24 PCs have answered, as of 09:41".
pub fn summary(told: &[Told], around: &Around<'_>) -> String {
    let waiting = told.iter().filter(|told| told.answer.is_none()).count();
    let answered = told.iter().filter(|told| told.report().is_some()).count();
    match (told, waiting) {
        ([], _) => "No PC is connected right now.".into(),
        ([only], 1) => format!("Asking {}…", only.label),
        ([only], _) => match only.report() {
            Some(report) => format!("{}, as of {}", only.label, time_of(report.at, around)),
            None => only.label.clone(),
        },
        (many, 0) => format!("{answered} of {} PCs have answered", many.len()),
        (many, _) => format!("Asking… {answered} of {} PCs have answered", many.len()),
    }
}

/// Why something isn't there. `None` if there is nothing to say.
pub fn problem(told: &[Told]) -> Option<String> {
    let failed: Vec<_> = told
        .iter()
        .filter_map(|told| {
            Some((told.label.clone(), told.answer.as_ref()?.as_ref().err()?.clone()))
        })
        .collect();
    if !failed.is_empty() {
        return Some(crate::app::not_done(&failed));
    }
    let [only] = told else { return None };
    let unread = &only.report()?.unread;
    (!unread.is_empty()).then(|| format!("Windows didn't tell {}.", unread.join(", ")))
}

/// What stands where nothing can be listed.
pub fn empty(told: &[Told], page: Page) -> &'static str {
    let answered: Vec<_> = told.iter().filter_map(Told::report).collect();
    let is_waiting = told.iter().any(|told| told.answer.is_none());
    match page {
        _ if answered.is_empty() && is_waiting => "The answer is on its way.",
        _ if answered.is_empty() => "Nothing has been told.",
        Page::Accounts if answered.iter().all(|report| report.people.is_none()) => {
            "Only a console with the Admin role is told who uses a PC."
        }
        _ => "",
    }
}

/// One table for each kind of thing, for a workbook. Those that nobody may see aren't
/// there.
pub fn tables(told: &[Told]) -> Vec<(&'static str, Table)> {
    let reports: Vec<_> =
        told.iter().filter_map(|told| Some((told.label.as_str(), told.report()?))).collect();
    let text = |text: &str| Cell::Text(text.to_owned());
    let at = |ms: Option<i64>| match ms.and_then(|ms| Timestamp::from_millisecond(ms).ok()) {
        Some(at) => Cell::Moment(at),
        None => Cell::Text(String::new()),
    };
    let on = |day: Option<Day>| match day.and_then(date) {
        Some(day) => Cell::Day(day),
        None => Cell::Text(String::new()),
    };
    let gigabytes = |bytes: u64| Cell::Count((bytes as f64 / GB).round() as u64);
    let yes = |is: bool| text(if is { "Yes" } else { "" });
    let table = |columns: &[(&'static str, Width)], rows: Vec<Vec<Cell>>| {
        let mut all = vec![("PC", Width::Name), ("Name", Width::Name)];
        all.extend_from_slice(columns);
        let columns = all.into_iter().map(|(title, width)| Column { title, width }).collect();
        Table { columns, rows, measure: 0 }
    };
    // Every row begins with whose it is.
    let start = |label: &str, report: &SystemReport| vec![text(&report.computer.name), text(label)];
    let each = |cells: &dyn Fn(&SystemReport) -> Vec<Vec<Cell>>| -> Vec<Vec<Cell>> {
        let of_one = |(label, report): &(&str, &SystemReport)| {
            let start = start(label, report);
            let rows = cells(report).into_iter();
            rows.map(|row| start.iter().cloned().chain(row).collect()).collect::<Vec<_>>()
        };
        reports.iter().flat_map(of_one).collect()
    };

    let pcs = each(&|report| {
        let (computer, windows) = (&report.computer, &report.windows);
        vec![vec![
            text(&computer.model),
            text(computer.serial.as_deref().unwrap_or_default()),
            text(&computer.processor),
            Cell::Count(u64::from(computer.threads)),
            Cell::Memory(computer.memory),
            text(computer.firmware.as_deref().unwrap_or_default()),
            on(computer.firmware_from),
            text(&windows.name),
            text(&windows.version),
            text(&windows.build),
            at(windows.installed),
            at(windows.started),
            text(&belongs_to(report)),
        ]]
    });
    let drives = each(&|report| {
        let row = |volume: &Volume| {
            vec![
                text(&volume.letter),
                text(&volume.label),
                text(&volume.format),
                gigabytes(volume.size),
                gigabytes(volume.free),
                yes(volume.removable),
                text(if volume.size == 0 { NOT_READABLE } else { "" }),
            ]
        };
        report.volumes.iter().map(row).collect()
    });
    let network = each(&|report| {
        let row = |connection: &Connection| {
            let kind = match connection.kind {
                ConnectionKind::Cable => "Cable",
                ConnectionKind::Wireless => "Wireless",
                ConnectionKind::Other => "Other",
            };
            vec![
                text(&connection.name),
                text(kind),
                yes(connection.is_up),
                text(&connection.device),
                text(&hardware(connection)),
                text(&connection.speed.map(speed).unwrap_or_default()),
                text(&connection.addresses.join(", ")),
                text(&connection.gateways.join(", ")),
                text(&connection.name_servers.join(", ")),
                yes(connection.automatic),
            ]
        };
        report.connections.iter().map(row).collect()
    });
    let programs = each(&|report| {
        let programs = report.programs.iter();
        let rows = programs.map(|program| {
            vec![
                text(&program.name),
                text(&program.version),
                text(&program.publisher),
                on(program.installed),
                yes(program.for_one_user),
            ]
        });
        rows.collect()
    });
    let (small, medium, name, wide) = (Width::Small, Width::Medium, Width::Name, Width::Wide);
    let mut tables = vec![
        (
            "PCs",
            table(
                &[
                    ("Model", name),
                    ("Serial number", name),
                    ("Processor", wide),
                    ("Threads", small),
                    ("Memory", small),
                    ("Firmware", name),
                    ("Firmware from", medium),
                    ("Windows", name),
                    ("Version", small),
                    ("Build", small),
                    ("Installed", medium),
                    ("Running since", medium),
                    ("Belongs to", name),
                ],
                pcs,
            ),
        ),
        (
            "Drives",
            table(
                &[
                    ("Drive", small),
                    ("Label", name),
                    ("Format", small),
                    ("Size (GB)", small),
                    ("Free (GB)", small),
                    ("Removable", small),
                    ("Note", name),
                ],
                drives,
            ),
        ),
        (
            "Network",
            table(
                &[
                    ("Connection", name),
                    ("Kind", small),
                    ("Connected", small),
                    ("Card", wide),
                    ("Hardware address", name),
                    ("Speed", small),
                    ("Addresses", wide),
                    ("Gateway", name),
                    ("Name servers", name),
                    ("Set by the network", small),
                ],
                network,
            ),
        ),
        (
            "Programs",
            table(
                &[
                    ("Program", wide),
                    ("Version", name),
                    ("Publisher", name),
                    ("Installed", medium),
                    ("Only for one user", small),
                ],
                programs,
            ),
        ),
    ];
    if reports.iter().any(|(_, report)| report.people.is_some()) {
        let people = |report: &SystemReport| report.people.clone().unwrap_or_default();
        let accounts = each(&|report| {
            let row = |account: Account| {
                vec![
                    text(&account.name),
                    text(&account.full_name),
                    yes(account.is_admin),
                    yes(account.is_off),
                    at(account.last_sign_in),
                ]
            };
            people(report).accounts.into_iter().map(row).collect()
        });
        let wireless = each(&|report| {
            let networks = people(report).wireless.into_iter();
            networks.map(|network| vec![text(&network.name), on(network.last_used)]).collect()
        });
        let nearby = each(&|report| {
            let all = people(report).neighbours.into_iter();
            all.map(|one| vec![text(&one.address), text(&one.hardware.to_string())]).collect()
        });
        let columns = [
            ("Account", name),
            ("Full name", name),
            ("Administrator", small),
            ("Switched off", small),
            ("Last signed in", medium),
        ];
        tables.push(("Accounts", table(&columns, accounts)));
        tables.push(("Wireless", table(&[("Network", name), ("Last used", medium)], wireless)));
        let columns = [("Address", name), ("Hardware address", name)];
        tables.push(("Nearby devices", table(&columns, nearby)));
    }
    tables
}

/// The way Windows writes sizes: 1 GB has 1024 MB.
fn size(bytes: u64) -> String {
    let gigabytes = bytes as f64 / GB;
    match gigabytes {
        many if many >= 1000.0 => format!("{} TB", rounded(many / 1024.0)),
        some if some >= 1.0 => format!("{} GB", rounded(some)),
        _ => format!("{:.0} MB", bytes as f64 / MB),
    }
}

/// One place after the point is enough, and none for large numbers.
fn rounded(number: f64) -> String {
    if number >= 100.0 {
        return format!("{number:.0}");
    }
    let text = format!("{number:.1}");
    text.strip_suffix(".0").map_or(text.clone(), str::to_owned)
}

fn date((year, month, day): Day) -> Option<Date> {
    Date::new(year, month, day).ok()
}

fn day_in_words(day: Day) -> String {
    date(day).map(|day| day.strftime("%-d %b %Y").to_string()).unwrap_or_default()
}

fn date_of(ms: i64, around: &Around<'_>) -> String {
    let at = Timestamp::from_millisecond(ms).unwrap_or_default();
    at.to_zoned_datetime(around.zone.clone()).strftime("%-d %b %Y").to_string()
}

fn time_of(ms: i64, around: &Around<'_>) -> String {
    let at = Timestamp::from_millisecond(ms).unwrap_or_default();
    at.to_zoned_datetime(around.zone.clone()).strftime("%H:%M").to_string()
}

/// After that, the year says more than the time.
const A_LONG_TIME: SignedDuration = SignedDuration::from_hours(300 * 24);

/// Such as "Today, 08:12", "21 Dec, 08:12" or, if that is long ago, "21 Dec 2024".
fn moment(ms: i64, around: &Around<'_>) -> String {
    let at = Timestamp::from_millisecond(ms).unwrap_or_default();
    let at = at.to_zoned_datetime(around.zone.clone());
    let is_today = at.date() == around.now.to_zoned_datetime(around.zone.clone()).date();
    let is_recent = around.now.duration_since(at.timestamp()) < A_LONG_TIME;
    let format = match is_today {
        true => "Today, %H:%M",
        false if is_recent => "%-d %b, %H:%M",
        false => "%-d %b %Y",
    };
    at.strftime(format).to_string()
}

#[cfg(test)]
mod tests {
    use rw_proto::{Computer, InstalledProgram, Neighbour, People, WindowsFacts};

    use super::*;

    const HOUR: i64 = 3_600_000;

    #[test]
    fn times_are_short_enough_for_a_column() {
        let cards = HashMap::new();
        let moment = |hours: i64| moment(NOW - hours * HOUR, &around(&cards));
        assert_eq!([moment(2), moment(10)], ["Today, 07:30", "28 Dec, 23:30"]);
        assert_eq!([moment(24 * 200), moment(24 * 400)], ["12 Jun, 09:30", "24 Nov 2025"]);
    }

    /// Tuesday, 29 December 2026, 09:30 in UTC.
    const NOW: i64 = 1_798_536_600_000;

    fn around(cards: &HashMap<HardwareAddress, String>) -> Around<'_> {
        static UTC: TimeZone = TimeZone::UTC;
        Around { now: Timestamp::from_millisecond(NOW).unwrap(), zone: &UTC, cards }
    }

    fn report(name: &str, free: u64, programs: &[(&str, &str)]) -> SystemReport {
        let program = |(name, version): &(&str, &str)| InstalledProgram {
            name: (*name).into(),
            version: (*version).into(),
            publisher: "Fairhand".into(),
            ..InstalledProgram::default()
        };
        SystemReport {
            at: NOW,
            computer: Computer {
                name: name.into(),
                model: "Fenwick Study 40".into(),
                memory: 16 << 30,
                memory_free: 5 << 30,
                threads: 8,
                firmware: Some("Fenwick 1.18".into()),
                firmware_from: Some((2025, 3, 11)),
                ..Computer::default()
            },
            windows: WindowsFacts {
                name: "Windows 11 Education".into(),
                version: "25H2".into(),
                build: "26200.7462".into(),
                started: Some(NOW - HOUR),
                ..WindowsFacts::default()
            },
            volumes: vec![Volume {
                letter: "C:".into(),
                label: "Windows".into(),
                format: "NTFS".into(),
                size: 476 << 30,
                free: free << 30,
                removable: false,
            }],
            programs: programs.iter().map(program).collect(),
            ..SystemReport::default()
        }
    }

    fn told(label: &str, report: SystemReport) -> Told {
        Told { label: label.into(), answer: Some(Ok(report.into())) }
    }

    fn texts(view: &View) -> Vec<String> {
        view.lines.iter().map(|line| line.row().label.to_string()).collect()
    }

    #[test]
    fn one_pc_is_shown_in_detail() {
        let cards = HashMap::new();
        let around = around(&cards);
        let only = [told("Amira Khan", report("LAB-01", 20, &[]))];
        let seen = texts(&view(&only, Page::Overview, "", &around));
        for wanted in [
            "Computer",
            "Name, LAB-01",
            "Memory, 16 GB, 5 GB free",
            "Firmware, Fenwick 1.18 from 11 Mar 2025",
            "Version, 25H2, build 26200.7462",
            "Running since, Today, 08:30",
            "C: Windows, NTFS, Only 20 GB free of 476 GB",
        ] {
            assert!(seen.iter().any(|line| line == wanted), "{wanted} isn't in {seen:#?}");
        }
        assert!(!seen.iter().any(|line| line.starts_with("Serial number")), "nobody knows it");
        assert_eq!(
            texts(&view(&only, Page::Overview, "BUILD", &around)),
            ["Windows", "Version, 25H2, build 26200.7462"]
        );
        assert!(view(&only, Page::Overview, "zebra", &around).lines.is_empty());
        assert_eq!(summary(&only, &around), "Amira Khan, as of 09:30");
    }

    #[test]
    fn several_pcs_stand_side_by_side() {
        let cards = HashMap::new();
        let around = around(&cards);
        let mut second = report("LAB-02", 200, &[("Writer", "16.7")]);
        second.volumes.push(Volume { size: 100 << 30, free: 30 << 30, ..Volume::default() });
        let all = [
            told("Amira Khan", report("LAB-01", 20, &[("Draw", "7"), ("Writer", "16.8")])),
            told("LAB-02", second),
            told("LAB-03", report("LAB-03", 300, &[("Writer", "16.8")])),
        ];
        let seen = view(&all, Page::Overview, "", &around);
        assert_eq!(seen.titles.len(), seen.widths.len());
        assert!(seen.lines.iter().all(|line| line.cells.len() == seen.titles.len()));
        let drives: Vec<_> = seen.lines.iter().map(|line| line.cells[4].clone()).collect();
        assert_eq!(drives.iter().map(|drive| drive.warn).collect::<Vec<_>>(), [true, false, false]);
        assert_eq!(drives[0].text, "C: only 20 GB free");
        assert_eq!(seen.lines[0].cells[0].note, "LAB-01");
        assert_eq!(seen.lines[1].cells[0].note, "");

        assert_eq!(
            texts(&view(&all, Page::Programs, "", &around)),
            [
                "Draw, Fairhand, 7, 1 PC, Only Amira Khan",
                "Writer, Fairhand, 2 versions, 16.7 to 16.8, All 3 PCs"
            ]
        );
        assert_eq!(view(&all, Page::Programs, "amira", &around).lines.len(), 1);
        assert_eq!(
            texts(&view(&all[..2], Page::Programs, "writer", &around)),
            ["Writer, Fairhand, 2 versions, 16.7 to 16.8, Both PCs"]
        );
    }

    #[test]
    fn missing_programs_are_named_by_their_pcs() {
        assert_eq!(some_names("Not on", &["LAB-03", "LAB-07"]), "Not on LAB-03, LAB-07");
        let many: Vec<_> = (0..9).map(|_| "x").collect();
        assert_eq!(some_names("Only", &many), "Only x, x, x, x, x and 4 others");
    }

    #[test]
    fn people_are_shown_only_where_they_were_told() {
        let card = HardwareAddress([2, 0, 0, 0, 0, 7]);
        let cards = HashMap::from([(card, "LAB-07".to_owned())]);
        let around = around(&cards);
        let without = [told("LAB-01", report("LAB-01", 100, &[]))];
        assert!(view(&without, Page::Accounts, "", &around).lines.is_empty());
        assert!(empty(&without, Page::Accounts).contains("Admin"));
        assert!(!tables(&without).iter().any(|(name, _)| *name == "Accounts"));

        let account = |name: &str, is_admin, is_off| Account {
            name: name.into(),
            is_admin,
            is_off,
            last_sign_in: (!is_off).then_some(NOW - 26 * HOUR),
            ..Account::default()
        };
        let people = People {
            accounts: vec![account("amira.khan", false, false), account("Guest", false, true)],
            neighbours: vec![Neighbour { address: "10.0.4.26".into(), hardware: card }],
            ..People::default()
        };
        let report = SystemReport { people: Some(people), ..report("LAB-01", 100, &[]) };
        let with = [told("LAB-01", report)];
        assert_eq!(
            texts(&view(&with, Page::Accounts, "", &around)),
            ["amira.khan, Standard, 28 Dec, 07:30", "Guest, Standard, switched off"]
        );
        let network = texts(&view(&with, Page::Network, "", &around));
        assert_eq!(network[1], format!("10.0.4.26, LAB-07 ({card})"));
        assert_eq!(empty(&with, Page::Accounts), "");
    }

    #[test]
    fn every_table_is_complete() {
        let people = People { accounts: vec![Account::default()], ..People::default() };
        let first = SystemReport { people: Some(people), ..report("LAB-01", 9, &[("Draw", "7")]) };
        let all = [told("Amira Khan", first), told("LAB-02", report("LAB-02", 9, &[]))];
        let tables = tables(&all);
        let names: Vec<_> = tables.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            ["PCs", "Drives", "Network", "Programs", "Accounts", "Wireless", "Nearby devices"]
        );
        for (name, table) in &tables {
            assert!(table.rows.iter().all(|row| row.len() == table.columns.len()), "{name}");
        }
        assert_eq!(tables[0].1.rows.len(), 2);
        assert_eq!(tables[3].1.rows[0][1], Cell::Text("Amira Khan".into()));
    }

    #[test]
    fn whoever_did_not_answer_is_named() {
        let cards = HashMap::new();
        let around = around(&cards);
        let asked = |answer| Told { label: "LAB-09".into(), answer };
        assert_eq!(summary(&[], &around), "No PC is connected right now.");
        assert_eq!(summary(&[asked(None)], &around), "Asking LAB-09…");
        assert_eq!(empty(&[asked(None)], Page::Overview), "The answer is on its way.");
        let both = [
            told("LAB-01", report("LAB-01", 9, &[])),
            asked(Some(Err("this needs the Teacher role".into()))),
        ];
        assert_eq!(summary(&both, &around), "1 of 2 PCs have answered");
        assert_eq!(
            problem(&both).unwrap(),
            "It didn't work for LAB-09: this needs the Teacher role"
        );
        let unread = vec!["who has an account".to_owned()];
        let gaps = SystemReport { unread, ..report("LAB-01", 9, &[]) };
        assert_eq!(
            problem(&[told("LAB-01", gaps)]).unwrap(),
            "Windows didn't tell who has an account."
        );
        assert_eq!(problem(&both[..1]), None);
    }

    #[test]
    fn sizes_and_speeds_read_like_in_windows() {
        assert_eq!(size(16 << 30), "16 GB");
        assert_eq!(size(511_000_000_000), "476 GB");
        assert_eq!(size(16_777_216_000), "15.6 GB");
        assert_eq!(size(300 << 20), "300 MB");
        assert_eq!(size(2_000_000_000_000), "1.8 TB");
        assert_eq!(speed(1_000_000_000), "1 Gbit/s");
        assert_eq!(speed(2_500_000_000), "2.5 Gbit/s");
        assert_eq!(speed(866_700_000), "867 Mbit/s");
    }
}
