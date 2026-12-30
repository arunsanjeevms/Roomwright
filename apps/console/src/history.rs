//! A history that several consoles share: how it is set up, and what was done at all of them.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use jiff::{Timestamp, tz::TimeZone};
use rw_console::{
    DatabaseError, DatabaseSettings, HistorySettings, HistoryState, LoggedAction, Rights, Secret,
};
use slint::SharedString;

use crate::{
    app::{App, LOG_ROWS, list, log_row, on},
    recording_words::moment,
    reports_words::grouped,
    storage::SecretFor,
    ui::{HistoryForm, SheetKind},
};

/// How long entries may stay there, in days. Zero means for ever.
const TERMS: [(u16, &str); 5] = [
    (30, "30 days"),
    (90, "90 days"),
    (365, "1 year"),
    (730, "2 years"),
    (0, "Until somebody deletes them"),
];

/// What the dialog about the shared history is about.
#[derive(Default)]
pub(crate) struct HistoryWork {
    /// The address of the server whose certificate is on show.
    server: RefCell<String>,
    /// What has worked, or what somebody may keep although it doesn't: the database and the
    /// password that was typed.
    settled: RefCell<Option<(DatabaseSettings, String)>>,
    /// The problem that was told last, so that it's told once.
    problem: RefCell<Option<String>>,
    /// Counts the questions about the log, so that a late answer isn't taken for another's.
    asked: Cell<u32>,
}

fn form_of(settings: &HistorySettings) -> HistoryForm {
    let HistorySettings { is_on, database, keep_days, .. } = settings;
    // Somebody may have written another number into the file.
    let is_enough = |(days, _): &(u16, &str)| *days == 0 || days >= keep_days;
    let keep = match keep_days {
        0 => TERMS.len() - 1,
        _ => TERMS.iter().position(is_enough).unwrap_or(0),
    };
    HistoryForm {
        is_on: *is_on,
        address: database.address.as_str().into(),
        database: database.database.as_str().into(),
        user: database.user.as_str().into(),
        certificate: database.certificate.as_str().into(),
        confirmed: !database.certificate.is_empty(),
        keep: keep as i32,
    }
}

fn settings_of(form: &HistoryForm) -> HistorySettings {
    let keep = usize::try_from(form.keep).unwrap_or(0).min(TERMS.len() - 1);
    let mut database = DatabaseSettings {
        address: form.address.as_str().into(),
        database: form.database.as_str().into(),
        user: form.user.as_str().into(),
        certificate: if form.confirmed { form.certificate.as_str().into() } else { String::new() },
    };
    database.tidy();
    HistorySettings { is_on: form.is_on, database, keep_days: TERMS[keep].0, forget_before: None }
}

/// What is missing before anybody can be asked.
fn check(form: &HistoryForm, has_password: bool) -> Result<(), String> {
    settings_of(form).database.check().map_err(|problem| problem.to_string())?;
    match () {
        () if !has_password => Err("The password is missing.".into()),
        () if !form.certificate.is_empty() && !form.confirmed => {
            Err("Say whether this is the right server first.".into())
        }
        () => Ok(()),
    }
}

/// Only a person can tell whether a certificate is the right one that this PC doesn't trust.
fn to_confirm(form: HistoryForm, fingerprint: &str, reason: &str) -> (HistoryForm, String) {
    let question = match form.certificate.is_empty() {
        true => format!("Is this the right server? Here is its fingerprint, because {reason}."),
        false => "The server shows another certificate than before. Ask whoever looks after it \
                  whether that's right."
            .into(),
    };
    (HistoryForm { certificate: fingerprint.into(), confirmed: false, ..form }, question)
}

/// What the account can't do. Empty if it can do everything.
fn limits(rights: Rights) -> &'static str {
    match (rights.read, rights.delete) {
        (true, true) => "",
        (true, false) => "This account may not delete anything there, so old entries stay.",
        (false, true) => {
            "This account may not read there, so reports here are about this console alone."
        }
        (false, false) => {
            "This account may only add entries. Reports here are about this console alone, and \
             old entries stay there."
        }
    }
}

/// How things stand, and whether it's about a problem. Empty while nothing is shared.
fn sentence(is_on: bool, state: &HistoryState, at: Timestamp, zone: &TimeZone) -> (String, bool) {
    if !is_on {
        return (String::new(), false);
    }
    let waiting = match state.waiting {
        0 => None,
        1 => Some("1 entry is".to_owned()),
        count => Some(format!("{} entries are", grouped(count as usize))),
    };
    let mut parts = Vec::new();
    match (&state.problem, waiting) {
        (Some(problem), Some(waiting)) => {
            parts.push(format!("{waiting} waiting here: {}.", problem.trim_end_matches('.')));
        }
        (Some(problem), None) => {
            parts.push(format!("It doesn't work right now: {}.", problem.trim_end_matches('.')));
        }
        (None, Some(waiting)) => parts.push(format!("{waiting} on the way.")),
        (None, None) => {}
    }
    if let Some(again) = state.again.filter(|again| *again > at) {
        let again = again.to_zoned_datetime(zone.clone()).strftime("%H:%M");
        parts.push(format!("It is tried again at {again}."));
    }
    parts.push(match state.arrived {
        Some(arrived) => {
            let arrived = moment(arrived, at, zone).replacen("Today", "today at", 1);
            match (state.waiting, &state.problem) {
                (0, None) => format!("Everything is there, as of {arrived}."),
                _ => format!("The last ones arrived {arrived}."),
            }
        }
        None => "Nothing has arrived there since this console was opened.".into(),
    });
    let limits = state.rights.map_or("", limits);
    if !limits.is_empty() {
        parts.push(limits.into());
    }
    (parts.join(" "), state.problem.is_some())
}

impl App {
    pub(crate) fn connect_history(self: &Rc<Self>) {
        self.window.set_history_terms(list(TERMS.map(|(_, term)| term.into()).to_vec()));
        on!(self, on_history_form_changed() => |app| app.history_form_changed());
        on!(self, on_share_history_now() => |app| app.console.share_history_now());
        on!(self, on_try_history(typed) => |app| app.ask_database(&typed, false));
        on!(self, on_save_history(typed) => |app| app.save_history(&typed));
        on!(self, on_action_log_other_from() => |app| app.fill_action_log());
    }

    /// Something about the shared history has changed.
    pub(crate) fn history_changed(&self) {
        let problem = self.console.history().problem;
        if self.history.problem.replace(problem.clone()) != problem
            && let Some(reason) = problem
        {
            let reason = reason.trim_end_matches('.').to_owned();
            self.toast(&format!("The shared history isn't up to date: {reason}"));
        }
        self.history_tick();
        self.with_reports(|view| view.offer_others(self));
    }

    /// Once a second while the dialog is open.
    pub(crate) fn history_tick(&self) {
        if self.window.get_sheet() == SheetKind::History {
            self.describe_history();
        }
    }

    fn describe_history(&self) {
        let is_on = self.console.settings().history.is_on;
        let (zone, now) = (&self.around.zone, Timestamp::now());
        let (text, warns) = sentence(is_on, &self.console.history(), now, zone);
        self.window.set_history_now(text.into());
        self.window.set_history_warns(warns);
    }

    // ---- The dialog

    pub(crate) fn history_sheet_opening(&self) {
        let settings = self.console.settings().history;
        self.history.server.replace(settings.database.address.clone());
        self.history.settled.take();
        self.window.set_history_form(form_of(&settings));
        self.window.set_history_note(SharedString::new());
        self.window.set_history_password(self.console.has_history_secret(&settings.database));
        self.describe_history();
    }

    fn history_form_changed(&self) {
        let mut form = self.window.get_history_form();
        if !form.certificate.is_empty() && *self.history.server.borrow() != form.address.trim() {
            // The certificate of one server says nothing about another.
            (form.certificate, form.confirmed) = (SharedString::new(), false);
            self.window.set_history_form(form.clone());
        }
        let database = settings_of(&form).database;
        self.window.set_history_password(self.console.has_history_secret(&database));
    }

    /// Connects to see whether it works, and then saves it if that is wanted.
    fn ask_database(&self, typed: &str, and_save: bool) {
        let form = self.window.get_history_form();
        let settings = settings_of(&form);
        let has_password = !typed.is_empty() || self.console.has_history_secret(&settings.database);
        self.window.set_history_note(SharedString::new());
        if let Err(problem) = check(&form, has_password) {
            return self.window.set_problem(problem.into());
        }
        self.window.set_problem(SharedString::new());
        self.window.set_history_trying(true);
        let secret = (!typed.is_empty()).then(|| Secret::new(typed));
        let typed = typed.to_owned();
        self.run(self.console.try_history(&settings.database, secret), move |app, result| {
            app.window.set_history_trying(false);
            let is_same = app.window.get_history_form() == form;
            if app.window.get_sheet() != SheetKind::History || !is_same {
                return;
            }
            app.database_answered(settings, typed, and_save, result);
        });
    }

    fn database_answered(
        &self,
        settings: HistorySettings,
        typed: String,
        and_save: bool,
        result: Result<Rights, DatabaseError>,
    ) {
        let problem = match result {
            Ok(rights) if rights.write => {
                if and_save {
                    return self.keep_history(settings, &typed);
                }
                self.history.settled.replace(Some((settings.database, typed)));
                let note = format!("It works. {}", limits(rights));
                return self.window.set_history_note(note.trim_end().into());
            }
            Ok(_) => "this account isn't allowed to add anything there".into(),
            Err(DatabaseError::UnknownCertificate { fingerprint, reason }) => {
                let before = self.window.get_history_form();
                let (form, question) = to_confirm(before, &fingerprint, &reason);
                self.history.server.replace(settings.database.address);
                self.window.set_history_form(form);
                return self.window.set_problem(question.into());
            }
            Err(error) => error.to_string(),
        };
        let mut text = format!("It doesn't work yet: {}.", problem.trim_end_matches('.'));
        if and_save {
            // The server may only be switched off right now.
            text += " Save once more to keep it like this anyway.";
            self.history.settled.replace(Some((settings.database, typed)));
        }
        self.window.set_problem(text.into());
    }

    fn save_history(&self, typed: &str) {
        let settings = settings_of(&self.window.get_history_form());
        let before = self.console.settings().history;
        let is_settled = {
            let settled = self.history.settled.borrow();
            let is_it = |(database, before): &(DatabaseSettings, String)| {
                *database == settings.database && before == typed
            };
            settled.as_ref().is_some_and(is_it)
        };
        let works_already = before.is_on
            && before.database == settings.database
            && typed.is_empty()
            && self.console.history().problem.is_none();
        if !settings.is_on || is_settled || works_already {
            self.keep_history(settings, typed);
        } else {
            self.ask_database(typed, true);
        }
    }

    fn keep_history(&self, settings: HistorySettings, typed: &str) {
        let was_on = self.console.settings().history.is_on;
        let (is_on, database) = (settings.is_on, settings.database.clone());
        let secret = (!typed.is_empty()).then(|| Secret::new(typed));
        let kept = match self.console.set_history(settings, secret) {
            Ok(kept) => kept,
            Err(error) => {
                let text = format!("The settings could not be saved: {error}.");
                return self.window.set_problem(text.into());
            }
        };
        if is_on || was_on {
            let place = format!("{} at {}", database.database, database.address);
            self.console.note("history.change", "", if is_on { &place } else { "off" });
        }
        let result = (self.around.keep_secret)(SecretFor::History, &kept);
        self.close_sheet();
        match result {
            Err(reason) => self.tell(
                "The password could not be kept",
                &format!(
                    "The history is shared until this console closes. After that, type the \
                     password again. The reason: {reason}."
                ),
            ),
            Ok(()) if is_on => self.toast("This console shares its history from now on"),
            Ok(()) if was_on => self.toast("This console's history stays here from now on"),
            Ok(()) => {}
        }
    }

    // ---- What was done

    /// The dialog begins with this console, which needs no answer from anywhere.
    pub(crate) fn action_log_opening(&self) {
        self.window.set_action_log_from(0);
        self.window.set_action_log_has_others(self.console.may_read_history());
        self.fill_action_log();
    }

    fn fill_action_log(&self) {
        let number = self.history.asked.get() + 1;
        self.history.asked.set(number);
        let window = &self.window;
        window.set_problem(SharedString::new());
        window.set_action_log(list(Vec::new()));
        let is_everywhere = window.get_action_log_from() == 1;
        window.set_action_log_busy(is_everywhere);
        if !is_everywhere {
            let actions = self.console.actions(Timestamp::MIN, Timestamp::MAX, LOG_ROWS);
            return self.show_action_log(actions.map_err(|error| error.to_string()));
        }
        let read = self.console.read_shared_actions(0..i64::MAX, LOG_ROWS);
        self.run(read, move |app, actions| {
            if app.history.asked.get() == number && app.window.get_sheet() == SheetKind::ActionLog {
                app.window.set_action_log_busy(false);
                app.show_action_log(actions);
            }
        });
    }

    fn show_action_log(&self, actions: Result<Vec<LoggedAction>, String>) {
        match actions {
            Ok(actions) => {
                let (now, zone) = (Timestamp::now(), &self.around.zone);
                let rows = actions.iter().map(|action| log_row(action, now, zone)).collect();
                self.window.set_action_log(list(rows));
            }
            Err(reason) => {
                let reason = reason.trim_end_matches('.');
                let text = format!("The action log could not be read: {reason}.");
                self.window.set_problem(text.into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> HistoryForm {
        HistoryForm {
            is_on: true,
            address: " db.school.example ".into(),
            database: "roomwright".into(),
            user: "room 4".into(),
            certificate: "AB:CD".into(),
            confirmed: true,
            keep: 2,
        }
    }

    #[test]
    fn what_is_written_comes_back() {
        let settings = settings_of(&form());
        assert_eq!((settings.keep_days, settings.is_on), (365, true));
        let tidy = HistoryForm { address: "db.school.example".into(), ..form() };
        assert_eq!(form_of(&settings), tidy);
        // A certificate that nobody has confirmed counts for nothing.
        let open = settings_of(&HistoryForm { confirmed: false, ..form() });
        assert_eq!(open.database.certificate, "");
        for (index, (days, _)) in TERMS.into_iter().enumerate() {
            let settings = HistorySettings { keep_days: days, ..HistorySettings::default() };
            assert_eq!(form_of(&settings).keep, index as i32);
            assert_eq!(settings_of(&form_of(&settings)), settings);
        }
        // Nothing is deleted sooner because of a number that isn't in the list.
        let odd = |keep_days| form_of(&HistorySettings { keep_days, ..HistorySettings::default() });
        assert_eq!([odd(1).keep, odd(100).keep, odd(5_000).keep], [0, 2, 4]);
    }

    #[test]
    fn what_is_missing_is_told() {
        let problem = |form: HistoryForm, has_password| check(&form, has_password).unwrap_err();
        assert_eq!(check(&form(), true), Ok(()));
        let nowhere = HistoryForm { address: "".into(), ..form() };
        assert_eq!(problem(nowhere, true), "The address is missing.");
        let nothing = HistoryForm { database: " ".into(), ..form() };
        assert_eq!(problem(nothing, true), "The name of the database is missing.");
        assert_eq!(problem(form(), false), "The password is missing.");
        let open = HistoryForm { confirmed: false, ..form() };
        assert_eq!(problem(open, true), "Say whether this is the right server first.");
    }

    #[test]
    fn a_person_says_whether_it_is_the_right_server() {
        let new = HistoryForm { certificate: "".into(), confirmed: false, ..form() };
        let (seen, question) = to_confirm(new, "12:34", "this PC doesn't know who made it");
        assert_eq!((seen.certificate.as_str(), seen.confirmed), ("12:34", false));
        assert!(question.starts_with("Is this the right server?"), "{question}");
        assert!(question.ends_with("because this PC doesn't know who made it."), "{question}");
        assert!(check(&seen, true).is_err());
        assert_eq!(check(&HistoryForm { confirmed: true, ..seen }, true), Ok(()));
        // Another one might be somebody who has taken its place.
        let (seen, question) = to_confirm(form(), "12:34", "");
        assert_eq!((seen.certificate.as_str(), seen.confirmed), ("12:34", false));
        assert!(question.starts_with("The server shows another certificate than before."));
    }

    #[test]
    fn it_says_how_things_stand() {
        let now: Timestamp = "2026-12-31T10:00:00Z".parse().unwrap();
        let say = |state: &HistoryState| sentence(true, state, now, &TimeZone::UTC);
        let mut state = HistoryState::default();
        let nothing = "Nothing has arrived there since this console was opened.";
        assert_eq!(say(&state), (nothing.into(), false));
        assert_eq!(sentence(false, &state, now, &TimeZone::UTC), (String::new(), false));
        state.waiting = 1;
        assert_eq!(say(&state).0, format!("1 entry is on the way. {nothing}"));
        (state.waiting, state.arrived) = (0, Some("2026-12-31T09:15:00Z".parse().unwrap()));
        state.rights = Some(Rights { write: true, read: true, delete: true });
        assert_eq!(say(&state).0, "Everything is there, as of today at 09:15.");
        state.rights = Some(Rights { write: true, read: true, delete: false });
        assert!(say(&state).0.ends_with("may not delete anything there, so old entries stay."));

        (state.waiting, state.rights) = (240, None);
        state.problem = Some("the server can't be reached".into());
        state.again = Some("2026-12-31T10:10:00Z".parse().unwrap());
        let text = "240 entries are waiting here: the server can't be reached. It is tried again \
                    at 10:10. The last ones arrived today at 09:15.";
        assert_eq!(say(&state), (text.into(), true));
        (state.waiting, state.again) = (0, Some(now));
        assert!(say(&state).0.starts_with("It doesn't work right now: the server can't be"));
        assert!(!say(&state).0.contains("tried again"), "that moment is over");
    }

    #[test]
    fn it_says_what_an_account_cant_do() {
        let rights = |read, delete| limits(Rights { write: true, read, delete });
        assert_eq!(rights(true, true), "");
        assert!(rights(false, true).contains("may not read"));
        assert!(rights(false, false).starts_with("This account may only add entries."));
    }
}
