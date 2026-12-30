//! Telling another system what happens in the room, and how it is set up.

use std::{cell::RefCell, rc::Rc};

use jiff::{Timestamp, tz::TimeZone};
use rw_cloud::{Hook, Problem, new_secret};
use rw_console::{EventGroup, FeedSettings, FeedState, Secret};
use slint::SharedString;

use crate::{
    app::{App, on},
    recording_words::moment,
    storage::SecretFor,
    ui::{EventsForm, SheetKind},
};

/// What the dialog about events is about.
#[derive(Default)]
pub(crate) struct EventsWork {
    /// The problem that was told last, so that it's told once.
    problem: RefCell<Option<String>>,
}

fn form_of(settings: &FeedSettings, address: &str) -> EventsForm {
    let has = |group: EventGroup| settings.groups.contains(&group);
    EventsForm {
        is_on: settings.is_on,
        address: address.into(),
        presence: has(EventGroup::Presence),
        hands: has(EventGroup::Hands),
        rules: has(EventGroup::Rules),
        equipment: has(EventGroup::Equipment),
        recordings: has(EventGroup::Recordings),
        actions: has(EventGroup::Actions),
    }
}

fn groups(form: &EventsForm) -> Vec<EventGroup> {
    let is_wanted = |group: &EventGroup| match group {
        EventGroup::Presence => form.presence,
        EventGroup::Hands => form.hands,
        EventGroup::Rules => form.rules,
        EventGroup::Equipment => form.equipment,
        EventGroup::Recordings => form.recordings,
        EventGroup::Actions => form.actions,
    };
    EventGroup::ALL.into_iter().filter(is_wanted).collect()
}

/// Whether events can be told there, as far as this PC can know it.
fn check(address: &str, secret: &Secret) -> Result<(), String> {
    Hook::new(address, secret).map(drop).map_err(|problem| match problem {
        Problem::NoSecret if secret.is_empty() => {
            "Type the secret that the other system gave you, or make one up.".into()
        }
        Problem::NoSecret => "This isn't a secret for signatures. They usually begin with \
                              “whsec_”, and then come only letters, digits and + / =."
            .into(),
        problem => problem.to_string(),
    })
}

fn read(form: &EventsForm, secret: &str) -> Result<(FeedSettings, Secret), String> {
    let secret = Secret::new(secret.trim());
    let settings = FeedSettings { is_on: form.is_on, groups: groups(form) };
    if form.is_on {
        check(&form.address, &secret)?;
        if settings.groups.is_empty() {
            return Err("Choose at least one kind of event.".into());
        }
    }
    Ok((settings, secret))
}

/// How things stand, and whether it's about a problem. Empty while nothing is told.
fn sentence(is_on: bool, state: &FeedState, at: Timestamp, zone: &TimeZone) -> (String, bool) {
    if !is_on {
        return (String::new(), false);
    }
    let events = |count: u64| match count {
        1 => "1 event".to_owned(),
        count => format!("{count} events"),
    };
    let mut parts = Vec::new();
    if let Some(problem) = &state.problem {
        let problem = problem.trim_end_matches('.');
        parts.push(match state.waiting {
            0 => format!("Events can't be told right now: {problem}."),
            1 => format!("1 event is waiting: {problem}."),
            count => format!("{} are waiting: {problem}.", events(count)),
        });
    }
    parts.push(match state.told {
        Some(told) => {
            let told = moment(told, at, zone);
            format!("The last event was told {}.", told.replacen("Today", "today at", 1))
        }
        None => "Nothing has been told since this console was opened.".into(),
    });
    if state.lost > 0 {
        parts.push(format!("{} got lost, because too many were waiting.", events(state.lost)));
    }
    (parts.join(" "), state.problem.is_some())
}

impl App {
    pub(crate) fn connect_events(self: &Rc<Self>) {
        on!(self, on_new_events_secret() => |app| match new_secret() {
            Ok(secret) => app.window.set_events_secret(secret.text().into()),
            Err(problem) => {
                let text = format!("Windows can't make up a secret: {problem}.");
                app.window.set_problem(text.into());
            }
        });
        on!(self, on_copy_events_secret() => |app| {
            match (app.around.copy)(&app.window.get_events_secret()) {
                Ok(()) => app.toast("Copied. Give it only to the system that hears the events"),
                Err(problem) => {
                    app.window.set_problem(format!("It can't be copied: {problem}.").into());
                }
            }
        });
        on!(self, on_try_events() => |app| app.try_events());
        on!(self, on_save_events() => |app| app.save_events());
    }

    /// Something about telling events has changed.
    pub(crate) fn feed_changed(&self) {
        let problem = self.console.feed().problem;
        if self.events.problem.replace(problem.clone()) != problem
            && let Some(reason) = problem
        {
            let reason = reason.trim_end_matches('.').to_owned();
            self.toast(&format!("The other system doesn't hear about events: {reason}"));
        }
        self.events_tick();
    }

    /// Once a second while the dialog is open.
    pub(crate) fn events_tick(&self) {
        if self.window.get_sheet() == SheetKind::Events {
            self.describe_events();
        }
    }

    fn describe_events(&self) {
        let is_on = self.console.settings().feed.is_on;
        let (zone, now) = (&self.around.zone, Timestamp::now());
        let (text, warns) = sentence(is_on, &self.console.feed(), now, zone);
        self.window.set_events_now(text.into());
        self.window.set_events_warns(warns);
    }

    pub(crate) fn events_sheet_opening(&self) {
        let kept = self.console.feed_secret();
        let form = form_of(&self.console.settings().feed, &kept.purpose);
        self.window.set_events_form(form);
        self.window.set_events_secret(kept.secret.text().into());
        self.window.set_events_note(SharedString::new());
        self.describe_events();
    }

    fn try_events(&self) {
        let form = self.window.get_events_form();
        let secret = Secret::new(self.window.get_events_secret().trim());
        self.window.set_events_note(SharedString::new());
        if let Err(problem) = check(&form.address, &secret) {
            return self.window.set_problem(problem.into());
        }
        self.window.set_problem(SharedString::new());
        self.window.set_events_trying(true);
        self.run(self.console.try_feed(&form.address, &secret), |app, result| {
            app.window.set_events_trying(false);
            if app.window.get_sheet() != SheetKind::Events {
                return;
            }
            match result {
                Ok(()) => {
                    let text = "It works. The other system has taken a test event.";
                    app.window.set_events_note(text.into());
                }
                Err(reason) => {
                    let reason = reason.trim_end_matches('.');
                    app.window.set_problem(format!("It doesn't work yet: {reason}.").into());
                }
            }
        });
    }

    fn save_events(&self) {
        let form = self.window.get_events_form();
        let (settings, secret) = match read(&form, &self.window.get_events_secret()) {
            Ok(read) => read,
            Err(problem) => return self.window.set_problem(problem.into()),
        };
        let was_on = self.console.settings().feed.is_on;
        let is_on = settings.is_on;
        let kept = match self.console.set_feed(settings, &form.address, Some(secret)) {
            Ok(kept) => kept,
            Err(error) => {
                let text = format!("The settings could not be saved: {error}.");
                return self.window.set_problem(text.into());
            }
        };
        if is_on || was_on {
            self.console.note("events.change", "", if is_on { "" } else { "off" });
        }
        let result = (self.around.keep_secret)(SecretFor::Events, &kept);
        self.close_sheet();
        // The secret doesn't have to stay in the window.
        self.window.set_events_secret(SharedString::new());
        match result {
            Err(reason) => self.tell(
                "The address could not be kept",
                &format!(
                    "Events are told until this console closes. After that, type the address \
                     and the secret again. The reason: {reason}."
                ),
            ),
            Ok(()) if is_on => self.toast("The other system hears about events from now on"),
            Ok(()) if was_on => self.toast("Nothing is told any more"),
            Ok(()) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";

    fn form() -> EventsForm {
        EventsForm {
            is_on: true,
            address: "https://events.school.example/room".into(),
            rules: true,
            recordings: true,
            ..EventsForm::default()
        }
    }

    #[test]
    fn what_is_chosen_comes_back() {
        let (settings, secret) = read(&form(), &format!(" {SECRET} ")).unwrap();
        assert_eq!(settings.groups, [EventGroup::Rules, EventGroup::Recordings]);
        assert_eq!(secret.text(), SECRET);
        assert_eq!(form_of(&settings, &form().address), form());
        // While it's off, nothing has to be right.
        let off = EventsForm { is_on: false, address: "x y".into(), ..EventsForm::default() };
        assert!(read(&off, "").is_ok());
    }

    #[test]
    fn what_is_missing_is_told() {
        let problem = |form: EventsForm, secret: &str| read(&form, secret).unwrap_err();
        let nowhere = EventsForm { address: "".into(), ..form() };
        assert_eq!(problem(nowhere, SECRET), "The address is missing.");
        let open = EventsForm { address: "http://school.example".into(), ..form() };
        assert!(problem(open, SECRET).starts_with("The address has to begin with https://"));
        assert!(problem(form(), "").starts_with("Type the secret"));
        assert!(problem(form(), "abc-").starts_with("This isn't a secret for signatures."));
        let nothing = EventsForm { rules: false, recordings: false, ..form() };
        assert_eq!(problem(nothing, SECRET), "Choose at least one kind of event.");
    }

    #[test]
    fn it_says_how_things_stand() {
        let now: Timestamp = "2026-12-30T10:00:00Z".parse().unwrap();
        let say = |state: &FeedState| sentence(true, state, now, &TimeZone::UTC);
        let mut state = FeedState::default();
        let nothing = "Nothing has been told since this console was opened.";
        assert_eq!(say(&state), (nothing.into(), false));
        assert_eq!(sentence(false, &state, now, &TimeZone::UTC), (String::new(), false));
        state.told = Some("2026-12-30T09:15:00Z".parse().unwrap());
        assert_eq!(say(&state).0, "The last event was told today at 09:15.");
        state.told = Some("2026-12-29T09:15:00Z".parse().unwrap());
        assert_eq!(say(&state).0, "The last event was told 29 Dec 2026 09:15.");
        (state.waiting, state.lost) = (3, 1);
        state.problem = Some("the server is too busy (503)".into());
        let text = "3 events are waiting: the server is too busy (503). The last event was told \
                    29 Dec 2026 09:15. 1 event got lost, because too many were waiting.";
        assert_eq!(say(&state), (text.into(), true));
    }
}
