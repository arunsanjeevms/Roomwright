//! Rules for the students' PCs: choosing, writing and ending them, and more time.
//!
//! Unlike other actions, rules also reach PCs that are away. The core gives them out
//! when these come back.

use std::{
    cell::{Cell, RefCell},
    io::Read,
    path::{Path, PathBuf},
    rc::Rc,
};

use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use rw_console::{Delivery, RulesOrder};
use rw_policy::{apps, apps::AppPattern, ruleset::RuleSet, sites};
use rw_proto::{Command, PublicKey, Reply, RulesCommand, RunCommand};
use rw_store::file_name;
use slint::{Model, ModelRc, SharedString, VecModel};
use tokio::task::spawn_blocking;

use crate::{
    app::{App, NewFile, list, not_done, on},
    files::Wanted,
    lesson::NOBODY,
    programs::ProgramList,
    room::Room,
    rules_form::{Draft, Problem, Tab, TypedTime, add_programs, add_websites, summary},
    rules_words::{Overview, moment, time_left},
    run::{pcs_in_words, sensible},
    ui::{RulesRow, SheetKind, TimeRow},
};

/// How long rules can last, in minutes, in the order of the dialog. Before these comes
/// "until I end them", and after them the end of the day.
const LASTING: [(i64, &str); 5] = [
    (30, "30 minutes"),
    (45, "45 minutes"),
    (60, "1 hour"),
    (90, "1 hour 30 minutes"),
    (120, "2 hours"),
];
/// Whatever is longer isn't a list that somebody made for a class.
const LARGEST_LIST: u64 = 2 << 20;

/// What the dialogs about rules are about.
#[derive(Default)]
pub(crate) struct RulesWork {
    /// The rules that are being written. 0 stands for new ones.
    id: Cell<u64>,
    /// The ones to choose when the list opens, if some were just written.
    latest: Cell<Option<u64>>,
    /// When the rules end, for each choice in the dialog.
    ends: RefCell<Vec<Option<i64>>>,
    /// Everything in the dialog as it was at first.
    before: RefCell<Draft>,
    /// And as it was when the teacher was asked about leaving without saving.
    asked: RefCell<Option<Draft>>,
    times: Rc<VecModel<TimeRow>>,
    /// The files of the programs that are offered for the list.
    open_now: RefCell<Vec<String>>,
}

impl App {
    pub(crate) fn connect_rules(self: &Rc<Self>) {
        self.window.set_rules_times(ModelRc::from(self.rules.times.clone()));
        self.window.set_rules_zone(self.around.zone.iana_name().unwrap_or("UTC").into());
        on!(self, on_use_rules() => |app| app.use_rules());
        on!(self, on_end_rules() => |app| app.end_rules());
        on!(self, on_pause_rules(on) => |app| app.pause_rules(on));
        on!(self, on_give_time(minutes) => |app| app.give_time(minutes));

        on!(self, on_new_rules() => |app| app.write_rules(&RuleSet::default()));
        on!(self, on_change_rules(index) => |app| {
            let sets = app.console.settings().rules.sets;
            if let Some(set) = usize::try_from(index).ok().and_then(|index| sets.get(index)) {
                app.write_rules(set);
            }
        });
        on!(self, on_look_for_open() => |app| app.look_for_open());
        on!(self, on_add_open_program(index) => |app| app.add_open_program(index));
        on!(self, on_import_list(websites) => |app| app.import_list(websites));
        on!(self, on_export_list(websites) => |app| app.export_list(websites));
        on!(self, on_add_time() => |app| app.rules.times.push(as_row(&TypedTime::default())));
        on!(self, on_take_time_out(index) => |app| {
            let index = index as usize;
            if index < app.rules.times.row_count() {
                app.rules.times.remove(index);
            }
        });
        on!(self, on_save_rules(password, forget) => |app| app.save_rules(&password, forget));
        on!(self, on_delete_rules() => |app| app.delete_rules());
        on!(self, on_leave_rules() => |app| app.leave_rules());
    }

    /// Fills a dialog before it opens.
    pub(crate) fn rules_sheet_opening(&self, kind: SheetKind) {
        let (window, now) = (&self.window, Timestamp::now());
        let room = self.room.borrow();
        match kind {
            SheetKind::Rules => {
                let sets = self.console.settings().rules.sets;
                let viewers = room.viewers();
                window.set_rules_audience(self.in_words(&room, &viewers).into());
                let chosen = self.rules.latest.take().or_else(|| self.own_rules_of(&viewers));
                let chosen = chosen.and_then(|id| sets.iter().position(|set| set.id == id));
                window.set_rule_set(chosen.unwrap_or(0) as i32);
                let row = |set: &RuleSet| RulesRow {
                    name: set.name.as_str().into(),
                    summary: summary(set).into(),
                    users: match self.console.who_has_rules(set.id).len() {
                        0 => SharedString::new(),
                        1 => "1 PC".into(),
                        count => format!("{count} PCs").into(),
                    },
                };
                window.set_rule_sets(list(sets.iter().map(row).collect()));
                let (ends, names): (Vec<_>, Vec<_>) =
                    lasting(now, &self.around.zone).into_iter().unzip();
                window.set_rules_lasting(list(names));
                self.rules.ends.replace(ends);
            }
            SheetKind::MoreTime => {
                let limited = who_is_limited(&room);
                let minutes = limited.iter().filter_map(|pc| room.minutes_left(pc));
                window.set_time_left(time_left(&minutes.collect::<Vec<_>>()).into());
                window.set_rules_audience(self.limited_in_words(&room, &limited).into());
            }
            _ => {}
        }
    }

    /// The rules of this console that the first of these PCs has.
    fn own_rules_of(&self, pcs: &[PublicKey]) -> Option<u64> {
        let own = self.console.public_key();
        let versions = pcs.iter().filter_map(|pc| Some(self.console.rules(pc).rules?.version));
        versions.filter(|version| version.library == own).map(|version| version.id).next()
    }

    fn limited_in_words(&self, room: &Room, limited: &[PublicKey]) -> String {
        match limited {
            [only] => room.label(only),
            all if all.len() == room.audience().len() => self.in_words(room, all),
            some => format!("{} students", some.len()),
        }
    }

    /// Fills in what applies to everyone who is shown, and what applies to whoever is
    /// chosen. The latter is also for the side panel.
    pub(crate) fn show_rules(&self, room: &Room, now: Timestamp) -> Overview {
        let of =
            |pcs: &[PublicKey]| Overview::new(&room.rules_of(pcs, now), now, &self.around.zone);
        let (everyone, chosen) = (of(&room.everyone_shown()), of(&room.viewers()));
        self.window.set_rules_chip(everyone.chip.into());
        self.window.set_rules_chip_paused(everyone.paused);
        self.window.set_rules_now(chosen.sentence.as_str().into());
        chosen
    }

    /// Takes over what PCs that are away still have to hear.
    pub(crate) fn sync_orders(&self) {
        let rules = self.console.settings().rules;
        self.room.borrow_mut().set_orders(&rules);
    }

    // ---- Using them

    fn use_rules(&self) {
        let sets = self.console.settings().rules.sets;
        let pick = |index: i32| usize::try_from(index).ok();
        let Some(set) = pick(self.window.get_rule_set()).and_then(|index| sets.get(index)) else {
            return;
        };
        let end = pick(self.window.get_rules_last());
        let until = end.and_then(|index| self.rules.ends.borrow().get(index).copied()).flatten();
        let pcs = self.room.borrow().viewers();
        let name = set.name.clone();
        self.order(&pcs, &RulesOrder::Use { set: set.id, until }, move |app, done, later| {
            let until = until.map(|at| moment(at, Timestamp::now(), &app.around.zone));
            let until = until.map(|at| format!(" until {at}")).unwrap_or_default();
            match later {
                None => format!("“{name}” applies to {done}{until}"),
                Some(later) if done.is_empty() => format!("“{name}” applies as soon as {later}"),
                Some(later) => {
                    format!("“{name}” applies to {done}{until}. The others get it when {later}")
                }
            }
        });
    }

    fn end_rules(&self) {
        let (mut in_place, mut then) = (Vec::new(), Vec::new());
        for pc in self.room.borrow().viewers() {
            match self.console.rules(&pc).rules {
                Some(rules) => {
                    in_place.push(pc);
                    then.push(rules.then.map(|usual| usual.name));
                }
                // It only would have heard of some, so there is nothing to end there.
                None => self.console.forget_order(&pc),
            }
        }
        if in_place.is_empty() {
            self.sync_orders();
            self.redraw();
            return self.toast("Nobody has rules now");
        }
        let again = then.first().cloned().flatten();
        let again = again.filter(|first| then.iter().all(|then| then.as_ref() == Some(first)));
        self.order(&in_place, &RulesOrder::TakeAway, move |_, done, later| match (later, again) {
            (None, Some(usual)) => format!("“{usual}” applies to {done} again"),
            (None, None) => format!("Ended the rules for {done}"),
            (Some(later), _) if done.is_empty() => format!("The rules end as soon as {later}"),
            (Some(later), _) => {
                format!("Ended the rules for {done}. For the others they end when {later}")
            }
        });
    }

    /// Gives an order to all of these PCs, now or when they're back. `said` puts into
    /// words what came of it: for whom it is done, and "3 PCs are back" for those that
    /// are away.
    fn order(
        &self,
        pcs: &[PublicKey],
        order: &RulesOrder,
        said: impl FnOnce(&App, &str, Option<&str>) -> String + Send + 'static,
    ) {
        if pcs.is_empty() {
            return self.toast("There are no PCs to give rules to");
        }
        let start =
            |pc: &PublicKey| (*pc, self.runtime.spawn(self.console.order_rules(pc, order.clone())));
        let orders: Vec<_> = pcs.iter().map(start).collect();
        let work = async move {
            let mut heard = Vec::new();
            for (pc, order) in orders {
                if let Ok(delivery) = order.await {
                    heard.push((pc, delivery.map_err(|error| error.to_string())));
                }
            }
            heard
        };
        self.run(work, move |app, heard| {
            app.sync_orders();
            app.redraw();
            let (mut done, mut later, mut failed) = (Vec::new(), Vec::new(), Vec::new());
            let room = app.room.borrow();
            for (pc, delivery) in heard {
                match delivery {
                    Ok(Delivery::Done) => done.push(pc),
                    Ok(Delivery::Later) => later.push(pc),
                    Err(reason) => failed.push((room.label(&pc), reason)),
                }
            }
            let who = match done.as_slice() {
                [] => String::new(),
                all if later.is_empty() && failed.is_empty() => app.in_words(&room, all),
                [only] => room.label(only),
                some => format!("{} students", some.len()),
            };
            let back = match later.as_slice() {
                [] => None,
                [only] => Some(format!("{} is back", room.name_of_pc(only))),
                many => Some(format!("{} are back", pcs_in_words(&room, many))),
            };
            drop(room);
            app.toast(&if failed.is_empty() {
                said(app, &who, back.as_deref())
            } else {
                not_done(&failed)
            });
        });
    }

    fn pause_rules(&self, on: bool) {
        let pcs = self.audience();
        let can_change =
            |pc: &PublicKey| self.console.rules(pc).rules.is_some_and(|rules| rules.paused != on);
        let pcs: Vec<PublicKey> = pcs.into_iter().filter(can_change).collect();
        if pcs.is_empty() {
            return self.toast("Nobody who has rules is connected right now");
        }
        let who = {
            let room = self.room.borrow();
            match pcs.as_slice() {
                [only] => room.label(only),
                all if all.len() == room.audience().len() => self.in_words(&room, all),
                some => format!("{} students", some.len()),
            }
        };
        self.ask_each(&pcs, &Command::Rules(RulesCommand::Pause(on)), move |app, failed| {
            app.toast(&match on {
                _ if !failed.is_empty() => not_done(&failed),
                true => format!("Paused the rules for {who}"),
                false => format!("The rules apply to {who} again"),
            });
        });
    }

    fn give_time(&self, minutes: i32) {
        let Ok(minutes) = u16::try_from(minutes) else { return };
        let (pcs, who) = {
            let room = self.room.borrow();
            let limited = who_is_limited(&room);
            let who = self.limited_in_words(&room, &limited);
            (limited, who)
        };
        if pcs.is_empty() {
            return self.toast(NOBODY);
        }
        self.ask_each(
            &pcs,
            &Command::Rules(RulesCommand::MoreTime(minutes)),
            move |app, failed| {
                app.toast(&if failed.is_empty() {
                    format!("Gave {who} {minutes} more minutes")
                } else {
                    not_done(&failed)
                });
            },
        );
    }

    // ---- Writing them

    /// Opens the dialog with these rules. Those with the number 0 are new.
    fn write_rules(&self, set: &RuleSet) {
        let (window, work) = (&self.window, &self.rules);
        let draft = Draft::of(set);
        work.id.set(set.id);
        work.times.set_vec(draft.times.iter().map(as_row).collect::<Vec<_>>());
        work.open_now.take();
        work.asked.take();
        window.set_rules_form(draft.form.clone());
        window.set_rules_tab(0);
        window.set_rules_new(set.id == 0);
        window.set_rules_open_now(list(Vec::new()));
        window.set_rules_password(self.console.settings().rules.password.is_some());
        window.set_rules_note(SharedString::new());
        window.set_rules_users(match self.console.who_has_rules(set.id).len() {
            0 => SharedString::new(),
            1 => "One PC has these rules and gets the change at once.".into(),
            count => format!("{count} PCs have these rules and get the change at once.").into(),
        });
        work.before.replace(draft);
        window.invoke_open(SheetKind::EditRules);
    }

    /// Everything as it is in the dialog right now.
    fn draft(&self) -> Draft {
        let times = self.rules.times.iter().map(|row| {
            let mut days = [false; 7];
            for (day, on) in days.iter_mut().zip(row.days.iter()) {
                *day = on;
            }
            TypedTime { days, from: row.from.into(), to: row.to.into() }
        });
        Draft { form: self.window.get_rules_form(), times: times.collect() }
    }

    fn leave_rules(&self) {
        let draft = self.draft();
        let is_known = draft == *self.rules.before.borrow()
            || self.rules.asked.borrow().as_ref() == Some(&draft);
        if is_known {
            return self.window.invoke_open(SheetKind::Rules);
        }
        self.rules.asked.replace(Some(draft));
        self.window.set_problem("Your changes aren't saved. Cancel once more to drop them.".into());
    }

    fn save_rules(&self, password: &str, forget: bool) {
        let set = match self.draft().read(self.rules.id.get()).and_then(|set| self.check_name(set))
        {
            Ok(set) => set,
            Err(problem) => return self.show_problem(problem),
        };
        if password.is_empty() && !forget {
            return self.keep_rules(set);
        }
        // Making a password hard to guess takes a moment.
        let password = zeroize::Zeroizing::new(password.to_owned());
        let console = self.console.clone();
        let change = async move {
            let change = move || {
                let new = Some(password.as_str()).filter(|new| !new.is_empty());
                console.set_rules_password(new).map_err(|error| error.to_string())
            };
            spawn_blocking(change).await.map_err(|error| error.to_string()).flatten()
        };
        self.run(change, |app, changed| match changed {
            Ok(()) => app.keep_rules(set),
            Err(reason) => app.show_problem(Problem::new(
                Tab::Time,
                format!("That password can't be used: {reason}."),
            )),
        });
    }

    fn check_name(&self, set: RuleSet) -> Result<RuleSet, Problem> {
        let name = set.name.to_lowercase();
        let sets = self.console.settings().rules.sets;
        match sets.iter().find(|other| other.id != set.id && other.name.to_lowercase() == name) {
            None => Ok(set),
            Some(other) => {
                let text = format!("There are rules called “{}” already.", other.name);
                Err(Problem::new(None, text))
            }
        }
    }

    fn show_problem(&self, problem: Problem) {
        if let Some(tab) = problem.tab {
            self.window.set_rules_tab(tab as i32);
        }
        self.window.set_problem(problem.text.into());
    }

    fn keep_rules(&self, set: RuleSet) {
        match self.console.save_rules(set) {
            Ok(id) => {
                self.rules.latest.set(Some(id));
                self.sync_orders();
                self.redraw();
                self.window.invoke_open(SheetKind::Rules);
            }
            Err(error) => {
                self.show_problem(Problem::new(None, format!("They could not be saved: {error}.")));
            }
        }
    }

    fn delete_rules(&self) {
        match self.console.delete_rules(self.rules.id.get()) {
            Ok(()) => {
                self.sync_orders();
                self.redraw();
                self.window.invoke_open(SheetKind::Rules);
            }
            Err(error) => {
                let text = format!("They could not be deleted: {error}.");
                self.show_problem(Problem::new(None, text));
            }
        }
    }

    // ---- Filling the lists

    /// Asks the PCs what is open there, to choose from it.
    fn look_for_open(&self) {
        let pcs = self.audience();
        if pcs.is_empty() {
            return self.window.set_problem(NOBODY.into());
        }
        self.gather(&pcs, &Command::Run(RunCommand::Programs), |app, answers| {
            let asked = answers.iter().map(|(pc, _)| (*pc, String::new()));
            let mut programs = ProgramList::new(asked.collect());
            for (pc, answer) in answers {
                if let Ok(Reply::Programs(open)) = answer {
                    programs.answered(pc, Ok(sensible(open)));
                }
            }
            let mut open = programs.rows(false);
            open.retain(|program| !program.essential);
            open.sort_by_cached_key(|program| program.name.to_lowercase());
            let labels = open.iter().map(|program| match program.name == program.file {
                true => program.name.clone(),
                false => format!("{} ({})", program.name, program.file).into(),
            });
            app.window.set_rules_open_now(list(labels.collect()));
            if open.is_empty() {
                app.window.set_problem("No programs are open that could be added.".into());
            }
            app.rules.open_now.replace(open.into_iter().map(|one| one.file.into()).collect());
        });
    }

    fn add_open_program(&self, index: i32) {
        let open = self.rules.open_now.borrow();
        let Some(file) = usize::try_from(index).ok().and_then(|index| open.get(index)) else {
            return;
        };
        match AppPattern::parse(file) {
            Ok(pattern) => self.add_to_list(false, &apps::export(&[pattern]), None),
            Err(error) => self.window.set_problem(format!("{file}: {error}.").into()),
        }
    }

    fn import_list(&self, websites: bool) {
        let mailbox = self.mailbox.clone();
        let done = move |paths: Vec<PathBuf>| {
            let Some(path) = paths.into_iter().next() else { return };
            let text = read_text(&path);
            mailbox.post(move |app| {
                let name = path.file_name().unwrap_or(path.as_os_str());
                let name = name.to_string_lossy().into_owned();
                match text {
                    Ok(text) => app.add_to_list(websites, &text, Some(&name)),
                    Err(reason) => {
                        app.window.set_rules_note(SharedString::new());
                        app.window.set_problem(format!("{name} can't be read: {reason}.").into());
                    }
                }
            });
        };
        (self.around.ask_which)(Wanted::List, Box::new(done));
    }

    /// Adds these lines to a list. If they come from a file, that is told.
    fn add_to_list(&self, websites: bool, text: &str, file: Option<&str>) {
        let window = &self.window;
        let mut form = window.get_rules_form();
        let added = if websites {
            let added = add_websites(&form.sites, text);
            form.sites = added.text.as_str().into();
            added
        } else {
            let added = add_programs(&form.apps, text);
            form.apps = added.text.as_str().into();
            added
        };
        window.set_rules_form(form);
        let Some(file) = file else { return };
        let note = match (added.count, websites) {
            (0, _) => format!("Nothing in {file} is new here."),
            (1, true) => format!("Added 1 website from {file}."),
            (1, false) => format!("Added 1 program from {file}."),
            (count, true) => format!("Added {count} websites from {file}."),
            (count, false) => format!("Added {count} programs from {file}."),
        };
        window.set_rules_note(note.as_str().into());
        window.set_problem(match added.unread {
            None => SharedString::new(),
            Some((first, 1)) => format!("{note} One line couldn't be read: {first}.").into(),
            Some((first, count)) => {
                format!("{note} {count} lines couldn't be read. The first is {first}.").into()
            }
        });
    }

    fn export_list(&self, websites: bool) {
        let form = self.window.get_rules_form();
        let (text, what) = if websites {
            (sites::export(&sites::import(&form.sites).patterns), "websites")
        } else {
            (apps::export(&apps::import(&form.apps).patterns), "programs")
        };
        if text.is_empty() {
            return self.window.set_problem("There is nothing in the list to save.".into());
        }
        let name = match form.name.trim() {
            "" => what.to_owned(),
            name => format!("{name} - {what}"),
        };
        let mailbox = self.mailbox.clone();
        let done = move |path: Option<PathBuf>| {
            let Some(path) = path else { return };
            // The way other programs on Windows write text.
            let saved = std::fs::write(&path, text.replace('\n', "\r\n"));
            mailbox.post(move |app| {
                let (note, problem) = match saved {
                    Ok(()) => (format!("Saved the list as {}.", path.display()), String::new()),
                    Err(error) => (String::new(), format!("The list could not be saved: {error}.")),
                };
                app.window.set_rules_note(note.into());
                app.window.set_problem(problem.into());
            });
        };
        (self.around.ask_where)(NewFile::List, format!("{}.txt", file_name(&name)), Box::new(done));
    }
}

/// Everyone the actions reach who can use their PC for a limited time.
fn who_is_limited(room: &Room) -> Vec<PublicKey> {
    room.audience().into_iter().filter(|pc| room.minutes_left(pc).is_some()).collect()
}

fn as_row(time: &TypedTime) -> TimeRow {
    TimeRow {
        days: ModelRc::new(VecModel::from(time.days.to_vec())),
        from: time.from.as_str().into(),
        to: time.to.as_str().into(),
    }
}

/// Every choice for how long rules last: when they end, and how the dialog says it.
fn lasting(now: Timestamp, zone: &TimeZone) -> Vec<(Option<i64>, SharedString)> {
    let mut choices = vec![(None, SharedString::from("Until I end them"))];
    for (minutes, name) in LASTING {
        // They end with a full minute, as the dialog says, and never too early.
        let end = (now + SignedDuration::from_mins(minutes)).as_second();
        let end = end + (60 - end.rem_euclid(60)) % 60;
        choices.push((Some(end), format!("{name}, until {}", moment(end, now, zone)).into()));
    }
    let today = now.to_zoned_datetime(zone.clone()).date();
    let midnight = today.tomorrow().and_then(|day| day.to_zoned_datetime(zone.clone()));
    if let Ok(midnight) = midnight {
        choices.push((Some(midnight.timestamp().as_second()), "Until the end of today".into()));
    }
    choices
}

/// Reads a text file from whatever program wrote it.
fn read_text(path: &Path) -> Result<String, String> {
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    file.take(LARGEST_LIST + 1).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > LARGEST_LIST {
        return Err("it is too large for a list".into());
    }
    let wide = |pair: fn([u8; 2]) -> u16| {
        let (pairs, _) = bytes[2..].as_chunks::<2>();
        String::from_utf16_lossy(&pairs.iter().copied().map(pair).collect::<Vec<_>>())
    };
    Ok(match bytes.as_slice() {
        [0xFF, 0xFE, ..] => wide(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => wide(u16::from_be_bytes),
        text => String::from_utf8_lossy(text).into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_end_with_a_full_minute() {
        let now: Timestamp = "2026-09-07T09:15:20Z".parse().unwrap();
        let zone = TimeZone::get("Europe/Berlin").unwrap();
        let choices = lasting(now, &zone);
        let names: Vec<&str> = choices.iter().map(|(_, name)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Until I end them",
                "30 minutes, until 11:46",
                "45 minutes, until 12:01",
                "1 hour, until 12:16",
                "1 hour 30 minutes, until 12:46",
                "2 hours, until 13:16",
                "Until the end of today",
            ]
        );
        let at = |time: &str| Some(time.parse::<Timestamp>().unwrap().as_second());
        assert_eq!(choices[0].0, None);
        assert_eq!(choices[1].0, at("2026-09-07T09:46:00Z"));
        // Midnight in Berlin.
        assert_eq!(choices[6].0, at("2026-09-07T22:00:00Z"));
        // A full minute stays as it is.
        let sharp: Timestamp = "2026-09-07T09:15:00Z".parse().unwrap();
        assert_eq!(lasting(sharp, &zone)[1].0, at("2026-09-07T09:45:00Z"));
    }

    #[test]
    fn lists_can_come_from_any_program() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("list.txt");
        let read = |bytes: &[u8]| {
            std::fs::write(&path, bytes).unwrap();
            read_text(&path)
        };
        let text = "bücher.example\r\nspiele.example";
        assert_eq!(read(text.as_bytes()).as_deref(), Ok(text));
        let wide = |bytes: fn(u16) -> [u8; 2]| {
            "\u{FEFF}".encode_utf16().chain(text.encode_utf16()).flat_map(bytes).collect::<Vec<_>>()
        };
        assert_eq!(read(&wide(u16::to_le_bytes)).as_deref(), Ok(text));
        assert_eq!(read(&wide(u16::to_be_bytes)).as_deref(), Ok(text));
        assert_eq!(read(b"").as_deref(), Ok(""));
        assert_eq!(read(&[0xFF, 0xFE, b'a']).as_deref(), Ok(""));
        assert!(read(&vec![b'a'; LARGEST_LIST as usize + 1]).unwrap_err().contains("too large"));
        assert!(read_text(&folder.path().join("gone.txt")).is_err());
    }
}
