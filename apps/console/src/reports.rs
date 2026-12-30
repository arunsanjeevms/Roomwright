//! The window with reports about how the PCs are used, and the choice of what they note.

use std::{
    cell::{Cell as Slot, RefCell},
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use jiff::{Timestamp, civil::Date, tz::TimeZone};
use rw_console::{CollectedNote, ConsoleHandle, SharedPc};
use rw_proto::{PublicKey, Role, SiteDetail};
use rw_report::{About, By, Question, Report, Table, Width, to_csv, to_xlsx};
use rw_store::file_name;
use slint::{CloseRequestResponse, ComponentHandle, Global, SharedString, Timer, TimerMode};
use tokio::task::spawn_blocking;

use crate::{
    app::{App, NewFile, TOAST_TIME, capital, list, on, scheme},
    reports_words::{
        Chart, KEPT_HERE, KEPT_THERE, MOST_ROWS, Period, about_label, chart, choice_of, columns,
        days_in_words, form_of, largest, notes_in_words, parse_day, sum_in_words, time_of,
        way_label,
    },
    ui::{NotesForm, ReportRow, ReportState, ReportsWindow, Theme},
};

/// How large the window opens, in logical pixels.
const USUAL_SIZE: (f32, f32) = (1120.0, 780.0);
/// Whoever is typing isn't done yet, and new notes often come from many PCs at once.
const PAUSE: Duration = Duration::from_millis(250);

/// Whose notes count.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Who {
    Everyone,
    /// Those that are chosen in the main window.
    Chosen,
    Group(Vec<String>),
}

/// What the window asks for, with everything the answer needs.
struct Asked {
    question: Question,
    /// Whether the notes of every console count that shares its history.
    is_everywhere: bool,
    names: HashMap<PublicKey, String>,
    /// Which part of a saved file says what, in the order of its lines.
    about: Vec<(&'static str, String)>,
    /// What a file is called without its ending.
    name: String,
}

/// An answer that is on show.
struct Shown {
    about: About,
    by: By,
    table: Table,
    zone: TimeZone,
    described: Vec<(&'static str, String)>,
    name: String,
    /// When the shared history was read, if that's where it is from.
    shared: Option<Timestamp>,
    /// Which column the rows are in the order of, and whether the largest comes first.
    order: (usize, bool),
}

pub struct ReportsView {
    window: ReportsWindow,
    /// A closed window is kept, ready for the next time.
    is_open: Slot<bool>,
    /// Counts the questions, so that a late answer isn't taken for the latest one's.
    number: Slot<u32>,
    whose: RefCell<Vec<Who>>,
    shown: RefCell<Option<Shown>>,
    pause: Timer,
    toast_timer: Timer,
}

#[derive(Default)]
pub struct Reports(RefCell<Option<Rc<ReportsView>>>);

impl App {
    pub(crate) fn connect_reports(self: &Rc<Self>) {
        on!(self, on_open_reports() => |app| app.open_reports());
    }

    pub(crate) fn open_reports(self: &Rc<Self>) {
        let before = self.reports.0.borrow().clone();
        let view = match before.map_or_else(|| ReportsView::new(self).map(Rc::new), Ok) {
            Ok(view) => view,
            Err(error) => {
                let reason = format!("The reason: {error}.");
                return self.tell("The window could not be opened", &reason);
            }
        };
        self.reports.0.replace(Some(Rc::clone(&view)));
        if let Err(error) = view.open(self) {
            self.tell("The window could not be opened", &format!("The reason: {error}."));
        }
    }

    pub(crate) fn with_reports(&self, action: impl FnOnce(&ReportsView)) {
        let view = self.reports.0.borrow().clone();
        if let Some(view) = view.filter(|view| view.is_open.get()) {
            action(&view);
        }
    }

    /// The window with reports, if it is open.
    pub fn reports_window(&self) -> Option<ReportsWindow> {
        let view = self.reports.0.borrow();
        let open = view.as_ref().filter(|view| view.is_open.get());
        open.map(|view| view.window.clone_strong())
    }

    /// The same, also if it is only waiting to be used again.
    pub(crate) fn any_reports_window(&self) -> Option<ReportsWindow> {
        self.reports.0.borrow().as_ref().map(|view| view.window.clone_strong())
    }

    /// Notes have arrived, or a PC notes something else now.
    pub(crate) fn usage_changed(&self) {
        self.with_reports(|view| {
            view.describe_notes(self);
            // What everybody shares may be a lot, so it's only read when somebody asks.
            if !view.is_everywhere() {
                view.ask_soon(self);
            }
        });
    }
}

impl ReportsView {
    fn new(app: &Rc<App>) -> Result<Self, slint::PlatformError> {
        let window = ReportsWindow::new()?;
        Theme::get(&window).invoke_choose(scheme(app.console.settings().view.colours));
        window.set_subjects(list(About::ALL.map(|about| about_label(about).into()).to_vec()));
        window.set_periods(list(Period::ALL.map(|period| period.label().into()).to_vec()));
        let usual = Period::ALL.iter().position(|period| *period == Period::default());
        window.set_period(usual.unwrap_or(0) as i32);
        window.set_terms_there(list(KEPT_THERE.map(|(_, term)| term.into()).to_vec()));
        window.set_terms_here(list(KEPT_HERE.map(|(_, term)| term.into()).to_vec()));
        connect(&window, app);
        let view = Self {
            window,
            is_open: Slot::new(false),
            number: Slot::default(),
            whose: RefCell::default(),
            shown: RefCell::default(),
            pause: Timer::default(),
            toast_timer: Timer::default(),
        };
        view.offer_ways();
        Ok(view)
    }

    fn open(&self, app: &Rc<App>) -> Result<(), slint::PlatformError> {
        self.offer_groups(app);
        self.offer_others(app);
        self.describe_notes(app);
        app.console.collect_usage();
        self.ask(app);
        if self.is_open.replace(true) {
            (app.around.raise)(self.window.window());
            return Ok(());
        }
        (app.around.place_window)(self.window.window(), USUAL_SIZE, None);
        self.window.show()
    }

    fn close(&self) {
        self.pause.stop();
        self.number.set(self.number.get() + 1);
        self.shown.take();
        self.window.set_choosing(false);
        self.window.set_rows(list(Vec::new()));
        if self.is_open.replace(false) {
            let _ = self.window.hide();
        }
    }

    // ---- What is asked

    fn about(&self) -> About {
        let index = usize::try_from(self.window.get_subject()).unwrap_or(0);
        About::ALL.get(index).copied().unwrap_or_default()
    }

    fn way(&self) -> By {
        let ways = self.about().ways();
        let index = usize::try_from(self.window.get_way()).unwrap_or(0);
        ways.get(index).copied().unwrap_or(ways[0])
    }

    /// Goes on in the same way if the other subject has it, too.
    fn change_subject(&self) {
        let before = self.shown.borrow().as_ref().map(|shown| shown.by);
        let ways = self.about().ways();
        let same = before.and_then(|before| ways.iter().position(|way| *way == before));
        self.offer_ways();
        self.window.set_way(same.unwrap_or(0) as i32);
    }

    fn offer_ways(&self) {
        let about = self.about();
        let labels = about.ways().iter().map(|way| way_label(about, *way).into());
        self.window.set_ways(list(labels.collect()));
    }

    fn offer_groups(&self, app: &App) {
        let index = usize::try_from(self.window.get_group()).unwrap_or(0);
        let before = self.whose.borrow().get(index).cloned();
        let room = app.room.borrow();
        let groups = room.groups().into_iter().map(Who::Group);
        let whose: Vec<Who> = [Who::Everyone, Who::Chosen].into_iter().chain(groups).collect();
        let labels = whose.iter().map(|who| who.label().into());
        self.window.set_groups(list(labels.collect()));
        let same = before.and_then(|before| whose.iter().position(|who| *who == before));
        self.window.set_group(same.unwrap_or(0) as i32);
        self.whose.replace(whose);
    }

    fn is_everywhere(&self) -> bool {
        self.window.get_from_where() == 1
    }

    /// Other consoles are only a choice while there is a history to read.
    pub(crate) fn offer_others(&self, app: &App) {
        let has_others = app.console.may_read_history();
        self.window.set_has_others(has_others);
        self.window.set_shared(app.console.settings().history.is_on);
        if !has_others && self.is_everywhere() {
            self.window.set_from_where(0);
            self.ask_soon(app);
        }
    }

    /// `None` while a day is missing.
    fn days(&self, today: Date) -> Result<Option<(Date, Date)>, ()> {
        let window = &self.window;
        let index = usize::try_from(window.get_period()).unwrap_or(0);
        let period = Period::ALL.get(index).copied().unwrap_or_default();
        window.set_from_wrong(false);
        window.set_until_wrong(false);
        if period != Period::Days {
            return Ok(period.days(today));
        }
        let (from, until) = (window.get_from(), window.get_until());
        let (first, last) = (parse_day(&from), parse_day(&until));
        let is_backwards = first.zip(last).is_some_and(|(first, last)| last < first);
        window.set_from_wrong(first.is_none() && !from.trim().is_empty());
        window.set_until_wrong((last.is_none() || is_backwards) && !until.trim().is_empty());
        match (first, last) {
            (Some(first), Some(last)) if first <= last => Ok(Some((first, last))),
            // One day alone means only that one.
            (Some(first), None) if until.trim().is_empty() => Ok(Some((first, first))),
            _ => Err(()),
        }
    }

    /// `None` if somebody still has to type a day.
    fn question(&self, app: &App) -> Option<Asked> {
        let zone = app.around.zone.clone();
        let now = Timestamp::now().to_zoned_datetime(zone.clone());
        let days = self.days(now.date()).ok()?;
        let (about, by) = (self.about(), self.way());
        let settings = app.console.settings();
        let who = usize::try_from(self.window.get_group()).unwrap_or(0);
        let who = self.whose.borrow().get(who).cloned().unwrap_or(Who::Everyone);
        let pcs = match &who {
            Who::Everyone => None,
            Who::Chosen => Some(app.room.borrow().chosen().into_iter().collect()),
            Who::Group(path) => {
                let is_in = settings.pcs.iter().filter(|pc| pc.group.starts_with(path));
                Some(is_in.map(|pc| pc.key).collect::<HashSet<_>>())
            }
        };
        let words = self.window.get_words().trim().to_owned();
        let when =
            days.map_or_else(|| "all notes".to_owned(), |(first, last)| days_in_words(first, last));
        let subject = about_label(about);
        let mut described = vec![
            ("Report", format!("{subject}, {}", way_label(about, by).to_lowercase())),
            ("Time", capital(&when)),
            ("PCs", who.label()),
        ];
        let is_everywhere = self.is_everywhere();
        if is_everywhere {
            described.push(("Notes of", "Every console that shares its history".to_owned()));
        }
        if !words.is_empty() {
            described.push(("Looked for", words.clone()));
        }
        if !settings.school.trim().is_empty() {
            described.push(("School", settings.school.trim().to_owned()));
        }
        let made = now.strftime("%-d %b %Y, %H:%M").to_string();
        described.push(("Made with Roomwright", made));
        Some(Asked {
            question: Question {
                about,
                by,
                time: days.map_or(0..i64::MAX, |(first, last)| time_of(first, last, &zone)),
                pcs,
                words,
                zone,
            },
            is_everywhere,
            names: settings.pcs.iter().map(|pc| (pc.key, pc.label().to_owned())).collect(),
            about: described,
            name: file_name(&format!("{subject}, {when}")),
        })
    }

    /// Asks once nothing has changed for a moment.
    fn ask_soon(&self, app: &App) {
        let mailbox = app.mailbox.clone();
        self.pause.start(TimerMode::SingleShot, PAUSE, move || {
            mailbox.post(|app| app.with_reports(|view| view.ask(app)));
        });
    }

    fn ask(&self, app: &App) {
        self.pause.stop();
        let number = self.number.get() + 1;
        self.number.set(number);
        let Some(asked) = self.question(app) else {
            // What is on show has nothing to do with these days.
            self.shown.take();
            self.window.set_busy(false);
            self.window.set_state(ReportState::Empty);
            return;
        };
        self.window.set_busy(true);
        let then = move |app: &Rc<App>, answer: Result<Shown, String>| {
            app.with_reports(|view| {
                if view.number.get() == number {
                    view.show(app, answer);
                }
            });
        };
        if asked.is_everywhere {
            return app.run(answer_of_all(&app.console, asked), then);
        }
        let console = app.console.clone();
        let work = async move {
            let work = spawn_blocking(move || answer(&console, asked));
            work.await.map_err(|error| error.to_string())?
        };
        app.run(work, then);
    }

    // ---- What is shown

    fn show(&self, app: &App, answer: Result<Shown, String>) {
        let window = &self.window;
        window.set_busy(false);
        let mut answer = match answer {
            Ok(answer) => answer,
            Err(reason) => {
                self.shown.take();
                window.set_problem(format!("The reason: {reason}.").into());
                return window.set_state(ReportState::Failed);
            }
        };
        if answer.table.rows.is_empty() {
            self.shown.take();
            let notes = app.console.settings().reports.notes;
            let has_none = notes.is_none_or(|notes| notes.is_off())
                && answer.shared.is_none()
                && !app.console.has_usage();
            return window.set_state(match has_none {
                true => ReportState::NeverAsked,
                false => ReportState::Empty,
            });
        }
        let Shown { about, by, table, zone, .. } = &answer;
        let (sum, mut count) = sum_in_words(table, *about, *by, zone);
        if let Some(read) = answer.shared {
            let read = read.to_zoned_datetime(zone.clone()).strftime("%H:%M");
            count = format!("{count} · as of {read}");
        }
        window.set_sum(sum.into());
        window.set_note(count.into());
        let Chart { title, words, days, ticks } = match by {
            By::Day => chart(table, *about, zone),
            _ => Chart::default(),
        };
        window.set_days_title(title.into());
        window.set_days_words(words.into());
        window.set_days(list(days));
        window.set_ticks(list(ticks));
        let (columns, width, share) = columns(table, *by);
        window.set_columns_width(width);
        window.set_columns_share(share);
        window.set_columns(list(columns));

        // Somebody may have put the rows of the same report in another order.
        if let Some(before) = &*self.shown.borrow()
            && (before.about, before.by) == (*about, *by)
            && before.table.columns == table.columns
        {
            answer.order = before.order;
        }
        self.put_in_order(&mut answer);
        self.shown.replace(Some(answer));
        window.set_state(ReportState::Ready);
    }

    fn put_in_order(&self, shown: &mut Shown) {
        let (column, descending) = shown.order;
        shown.table.sort_by(column, descending);
        self.window.set_sorted(column as i32);
        self.window.set_descending(descending);
        let largest = largest(&shown.table);
        let titles = &shown.table.columns;
        let rows = shown.table.rows.iter().take(MOST_ROWS).map(|row| {
            let cells: Vec<SharedString> =
                row.iter().map(|cell| cell.in_words(&shown.zone).into()).collect();
            let told = titles.iter().zip(&cells).filter(|(_, cell)| !cell.is_empty());
            let words: Vec<String> =
                told.map(|(column, cell)| format!("{}: {cell}", column.title)).collect();
            let size = row.get(shown.table.measure).and_then(|cell| cell.size());
            ReportRow {
                bar: if largest > 0.0 { (size.unwrap_or(0.0) / largest) as f32 } else { 0.0 },
                words: words.join(", ").into(),
                cells: list(cells),
            }
        });
        self.window.set_rows(list(rows.collect()));
    }

    fn sort(&self, column: i32) {
        let Ok(column) = usize::try_from(column) else { return };
        if let Some(shown) = &mut *self.shown.borrow_mut() {
            let Some(chosen) = shown.table.columns.get(column) else { return };
            let is_name = matches!(chosen.width, Width::Name | Width::Wide);
            let (before, descending) = shown.order;
            // Large and new things first, but names from A to Z.
            shown.order = (column, if before == column { !descending } else { !is_name });
            self.put_in_order(shown);
        }
    }

    // ---- Files

    fn save(&self, app: &App, as_workbook: bool) {
        let shown = self.shown.borrow();
        let Some(Shown { name, .. }) = shown.as_ref() else { return };
        let (kind, ending) = match as_workbook {
            true => (NewFile::Workbook, "xlsx"),
            false => (NewFile::Csv, "csv"),
        };
        let mailbox = app.mailbox.clone();
        let done = move |path: Option<PathBuf>| {
            if let Some(path) = path {
                mailbox
                    .post(move |app| app.with_reports(|view| view.write(app, path, as_workbook)));
            }
        };
        (app.around.ask_where)(kind, format!("{name}.{ending}"), Box::new(done));
    }

    /// Writes what is on show, with every row and in the same order.
    fn write(&self, app: &App, path: PathBuf, as_workbook: bool) {
        let shown = self.shown.borrow();
        let Some(Shown { table, zone, described, .. }) = shown.as_ref() else { return };
        let (table, zone, described) = (table.clone(), zone.clone(), described.clone());
        let write = move || {
            let bytes = match as_workbook {
                true => to_xlsx(&table, &described, &zone),
                false => to_csv(&table, &zone),
            };
            std::fs::write(&path, bytes).map(|()| path).map_err(|error| error.to_string())
        };
        let work = async { spawn_blocking(write).await.map_err(|error| error.to_string()) };
        app.run(work, |app, saved| {
            app.with_reports(|view| {
                view.toast(&match saved.flatten() {
                    Ok(path) => format!("Saved {}", path.display()),
                    Err(reason) => format!("The report wasn't saved: {reason}"),
                });
            });
        });
    }

    // ---- What the PCs note

    /// Says how things stand along the bottom.
    fn describe_notes(&self, app: &App) {
        let settings = app.console.settings();
        let reports = &settings.reports;
        let state = |pc: &PublicKey| app.console.usage_state(pc);
        let label = |pc: &PublicKey| settings.pc(pc).map_or("A PC", |pc| pc.label()).to_owned();
        let problem = settings.pcs.iter().find_map(|pc| Some((pc.key, state(&pc.key)?.problem?)));
        let is_ours = |pc: &&PublicKey| app.console.role(pc).is_none_or(|role| role == Role::Admin);
        let waiting = reports.waiting.iter().filter(is_ours).count();
        let notes = reports.notes.unwrap_or_default();
        let mut words = match (settings.pcs.len(), notes.is_off()) {
            (0, _) => "There are no PCs yet".to_owned(),
            (_, true) => "This console asks for no notes".to_owned(),
            _ => format!("The PCs note {}", notes_in_words(&notes)),
        };
        match waiting {
            0 => {}
            1 => words += ". 1 PC hears of it when it's back",
            many => words += &format!(". {many} PCs hear of it when they are back"),
        }
        if let Some((pc, problem)) = &problem {
            words = format!("{}: {problem}", label(pc));
        }
        self.window.set_noted(words.into());
        self.window.set_noted_is_news(problem.is_some());
        let is_other = |pc: &&PublicKey| app.console.role(pc).is_some_and(|it| it != Role::Admin);
        let keys: Vec<PublicKey> = settings.pcs.iter().map(|pc| pc.key).collect();
        self.window.set_not_ours(keys.iter().filter(is_other).count() as i32);
        let only_names = |pc: &&PublicKey| state(pc).is_some_and(|it| it.most < SiteDetail::Pages);
        self.window.set_only_names(keys.iter().filter(only_names).count() as i32);
    }

    fn choose_notes(&self, app: &App) {
        let reports = app.console.settings().reports;
        self.window.set_notes_form(form_of(reports.notes, reports.keep_days));
        self.window.set_notes_problem(SharedString::new());
        self.describe_notes(app);
        self.window.set_choosing(true);
    }

    fn save_notes(&self, app: &App, form: &NotesForm) {
        let (notes, keep_days) = choice_of(form);
        if let Err(error) = app.console.set_usage(notes, keep_days) {
            let problem = format!("The choice could not be saved: {error}.");
            return self.window.set_notes_problem(problem.into());
        }
        self.window.set_choosing(false);
        self.describe_notes(app);
        self.toast(&match notes.is_off() {
            true => "The PCs stop noting".to_owned(),
            false => format!("The PCs note {}", notes_in_words(&notes)),
        });
        self.ask_soon(app);
    }

    fn forget_notes(&self, app: &App) {
        let console = app.console.clone();
        let work = async { spawn_blocking(move || console.forget_usage()).await };
        app.run(work, |app, forgotten| {
            app.with_reports(|view| {
                let reason = match forgotten {
                    Ok(Ok(())) => None,
                    Ok(Err(error)) => Some(error.to_string()),
                    Err(error) => Some(error.to_string()),
                };
                match reason {
                    None => {
                        view.window.set_choosing(false);
                        view.toast("All notes deleted");
                        view.ask(app);
                    }
                    Some(reason) => {
                        let problem = format!("The notes could not be deleted: {reason}.");
                        view.window.set_notes_problem(problem.into());
                    }
                }
            });
        });
    }

    fn toast(&self, text: &str) {
        self.window.set_toast(text.into());
        let window = self.window.as_weak();
        self.toast_timer.start(TimerMode::SingleShot, TOAST_TIME, move || {
            if let Some(window) = window.upgrade() {
                window.set_toast(SharedString::new());
            }
        });
    }
}

impl Who {
    fn label(&self) -> String {
        match self {
            Self::Everyone => "All PCs".to_owned(),
            Self::Chosen => "Those chosen in the room".to_owned(),
            Self::Group(path) => path.join(" / "),
        }
    }
}

/// An answer that still has to be found.
struct Wanted {
    about: About,
    by: By,
    zone: TimeZone,
    described: Vec<(&'static str, String)>,
    name: String,
}

impl Asked {
    fn split(self) -> (Question, HashMap<PublicKey, String>, Wanted) {
        let Self { question, names, about: described, name, .. } = self;
        let (about, by, zone) = (question.about, question.by, question.zone.clone());
        (question, names, Wanted { about, by, zone, described, name })
    }
}

impl Wanted {
    fn found(self, report: Report, shared: Option<Timestamp>) -> Shown {
        let Self { about, by, zone, described, name } = self;
        let table = report.finish();
        let order = match by {
            By::Day => (0, false),
            // The latest is the most interesting.
            By::Each => (0, true),
            _ => (table.measure, true),
        };
        Shown { about, by, table, zone, described, name, shared, order }
    }
}

/// Goes through the notes. That can take a while if there are many.
fn answer(console: &ConsoleHandle, asked: Asked) -> Result<Shown, String> {
    let (question, names, wanted) = asked.split();
    let time = question.time.clone();
    let mut report = Report::new(question, names);
    let read = console.read_usage(time, |collected| report.add(&collected.pc, &collected.note));
    read.map_err(|error| error.to_string())?;
    Ok(wanted.found(report, None))
}

/// The same with the notes of every console that shares its history.
fn answer_of_all(
    console: &ConsoleHandle,
    asked: Asked,
) -> impl Future<Output = Result<Shown, String>> + Send + use<> {
    let (question, names, wanted) = asked.split();
    let time = question.time.clone();
    let begin = move |pcs: Vec<SharedPc>| Report::new(question, with_others(names, pcs));
    let take = |report: &mut Report, collected: CollectedNote| {
        report.add(&collected.pc, &collected.note);
    };
    let read = console.read_shared_usage(time, begin, take);
    async {
        let report = read.await?;
        let sum_up = move || wanted.found(report, Some(Timestamp::now()));
        spawn_blocking(sum_up).await.map_err(|error| error.to_string())
    }
}

/// What this console calls its PCs, and what the others call theirs. Those have their room
/// behind the name, because every room may have a PC 1.
fn with_others(
    mut names: HashMap<PublicKey, String>,
    pcs: Vec<SharedPc>,
) -> HashMap<PublicKey, String> {
    for SharedPc { pc, desk, room, .. } in pcs {
        names.entry(pc).or_insert_with(|| match room.is_empty() {
            true => desk,
            false => format!("{desk} ({room})"),
        });
    }
    names
}

fn connect(window: &ReportsWindow, app: &Rc<App>) {
    /// `on!(on_name(arguments) => |view, app| what to do)`
    macro_rules! on {
        ($name:ident($($argument:ident),*) => |$view:ident, $app:ident| $body:expr) => {
            window.$name({
                let app = Rc::downgrade(app);
                move |$($argument),*| {
                    if let Some($app) = app.upgrade() {
                        $app.with_reports(|$view| $body);
                    }
                }
            });
        };
    }
    on!(on_ask() => |view, app| view.ask_soon(&app));
    on!(on_other_subject() => |view, app| {
        view.change_subject();
        view.ask(&app);
    });
    on!(on_sort(column) => |view, _app| view.sort(column));
    on!(on_save(as_workbook) => |view, app| view.save(&app, as_workbook));
    on!(on_choose_notes() => |view, app| view.choose_notes(&app));
    on!(on_save_notes(form) => |view, app| view.save_notes(&app, &form));
    on!(on_forget_notes() => |view, app| view.forget_notes(&app));
    window.window().on_close_requested({
        let app = Rc::downgrade(app);
        move || {
            if let Some(app) = app.upgrade() {
                app.with_reports(ReportsView::close);
            }
            CloseRequestResponse::HideWindow
        }
    });
}
