//! Sending recordings to a storage outside the room, and how it is set up.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};

use jiff::Timestamp;
use rw_cloud::{ServerKey, ask_for_key};
use rw_console::{KeptSecret, Secret, SendingSettings};
use slint::SharedString;
use tokio::task::spawn_blocking;

use crate::{
    app::{App, on},
    files::Wanted,
    storage_form,
    ui::{SheetKind, StorageForm},
};

/// What a secret is for that stays on this PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SecretFor {
    Storage,
    Events,
    History,
}

/// Keeps a secret where only this user can read it.
pub type KeepSecret = Box<dyn Fn(SecretFor, &KeptSecret) -> Result<(), String>>;

/// What the dialog about storage is about.
#[derive(Default)]
pub(crate) struct StorageWork {
    /// The key that a server has shown, and its address.
    server: RefCell<Option<(String, ServerKey)>>,
    before: RefCell<StorageForm>,
    asked: RefCell<Option<StorageForm>>,
    /// It was opened from the list of recordings, so it leads back to it.
    from_list: Cell<bool>,
    /// The problem that was told last, so that it's told once.
    problem: RefCell<Option<String>>,
}

impl App {
    pub(crate) fn connect_storage(self: &Rc<Self>) {
        on!(self, on_send_recordings() => |app| app.send_recordings());
        on!(self, on_send_again() => |app| app.console.send_again());
        on!(self, on_storage_form_changed() => |app| app.storage_form_changed());
        on!(self, on_ask_storage_server() => |app| app.ask_storage_server());
        on!(self, on_choose_storage_key() => |app| app.choose_storage_key());
        on!(self, on_try_storage(secret) => |app| app.try_storage(&secret));
        on!(self, on_save_storage(secret) => |app| app.save_storage(&secret));
        on!(self, on_leave_storage() => |app| app.leave_storage());
    }

    /// Something about the recordings on their way has changed.
    pub(crate) fn sending_changed(&self) {
        let sending = self.console.sending();
        let problem = sending.problem.clone().filter(|_| sending.waiting() > 0);
        if self.storage.problem.replace(problem.clone()) != problem
            && let Some(reason) = problem
        {
            let reason = reason.trim_end_matches('.').to_owned();
            self.toast(&format!("Recordings can't be sent to the storage right now: {reason}"));
        }
        self.recordings_moved();
    }

    // ---- The dialog

    pub(crate) fn storage_sheet_opening(&self) {
        let settings = self.console.settings().sending;
        let work = &self.storage;
        work.from_list.set(self.window.get_sheet() == SheetKind::Recordings);
        let key = ServerKey::read(&settings.storage.server_key);
        work.server.replace(key.map(|key| (settings.storage.address.clone(), key)));
        let form = storage_form::form_of(&settings);
        work.before.replace(form.clone());
        work.asked.take();
        self.window.set_storage_form(form);
        self.window.set_storage_note(SharedString::new());
        self.window.set_storage_secret(self.console.has_sending_secret(&settings.storage));
    }

    fn server_key(&self) -> Option<ServerKey> {
        self.storage.server.borrow().as_ref().map(|(_, key)| key.clone())
    }

    fn storage_form_changed(&self) {
        let mut form = self.window.get_storage_form();
        let is_other = |server: &(String, ServerKey)| server.0 != form.address.trim();
        if self.storage.server.borrow().as_ref().is_some_and(is_other) {
            // The key of one server says nothing about another.
            self.storage.server.take();
            (form.server_key, form.confirmed) = (SharedString::new(), false);
            self.window.set_storage_form(form.clone());
        }
        let mut storage = storage_form::storage_of(&form, None);
        storage.tidy(&mut Secret::default());
        self.window.set_storage_secret(self.console.has_sending_secret(&storage));
    }

    fn ask_storage_server(&self) {
        let address = self.window.get_storage_form().address.trim().to_owned();
        self.window.set_problem(SharedString::new());
        self.window.set_storage_asking(true);
        let ask = {
            let address = address.clone();
            async move {
                let asked = spawn_blocking(move || ask_for_key(&address)).await;
                asked.map_err(|error| error.to_string())?.map_err(|error| error.to_string())
            }
        };
        self.run(ask, move |app, key: Result<ServerKey, String>| {
            app.window.set_storage_asking(false);
            let mut form = app.window.get_storage_form();
            if form.address.trim() != address {
                // It has been changed meanwhile.
                return;
            }
            match key {
                Ok(key) => {
                    let is_known = app.server_key().is_some_and(|known| known == key);
                    form.confirmed &= is_known;
                    form.server_key = key.fingerprint().into();
                    app.storage.server.replace(Some((address, key)));
                    app.window.set_storage_form(form);
                }
                Err(reason) => {
                    let reason = reason.trim_end_matches('.');
                    app.window.set_problem(format!("The server didn't answer: {reason}.").into());
                }
            }
        });
    }

    fn choose_storage_key(&self) {
        let mailbox = self.mailbox.clone();
        let done = move |files: Vec<PathBuf>| {
            let Some(file) = files.into_iter().next() else { return };
            mailbox.post(move |app| {
                let mut form = app.window.get_storage_form();
                form.key_file = file.display().to_string().into();
                app.window.set_storage_form(form);
            });
        };
        (self.around.ask_which)(Wanted::KeyFile, Box::new(done));
    }

    /// What the dialog says, if it can work. Otherwise it tells what's wrong.
    fn read_storage(&self, typed: &str) -> Option<(SendingSettings, Option<Secret>)> {
        let before = self.console.settings().sending;
        let form = self.window.get_storage_form();
        let key = self.server_key();
        let read = storage_form::read(&form, key.as_ref(), typed, &before, Timestamp::now())
            .and_then(|(settings, secret)| {
                if settings.is_on() {
                    self.console.check_storage(&settings.storage, secret.as_ref())?;
                }
                Ok((settings, secret))
            });
        self.window.set_storage_note(SharedString::new());
        match read {
            Ok(read) => {
                self.window.set_problem(SharedString::new());
                Some(read)
            }
            Err(problem) => {
                self.window.set_problem(problem.into());
                None
            }
        }
    }

    fn try_storage(&self, typed: &str) {
        let Some((settings, secret)) = self.read_storage(typed) else { return };
        self.window.set_storage_trying(true);
        self.run(self.console.try_storage(&settings.storage, secret), |app, result| {
            app.window.set_storage_trying(false);
            if app.window.get_sheet() != SheetKind::Storage {
                return;
            }
            match result {
                Ok(()) => app.window.set_storage_note(
                    "It works. “Roomwright test.txt” has arrived there, and is taken away again \
                     if your account may delete files."
                        .into(),
                ),
                Err(reason) => {
                    let reason = reason.trim_end_matches('.');
                    app.window.set_problem(format!("It doesn't work yet: {reason}.").into());
                }
            }
        });
    }

    fn save_storage(&self, typed: &str) {
        let Some((settings, secret)) = self.read_storage(typed) else { return };
        let was_on = self.console.settings().sending.is_on();
        let (is_on, place) = (settings.is_on(), settings.storage.place());
        let is_automatic = settings.since.is_some();
        let kept = match self.console.set_sending(settings, secret) {
            Ok(kept) => kept,
            Err(error) => {
                let text = format!("The settings could not be saved: {error}.");
                return self.window.set_problem(text.into());
            }
        };
        if is_on || was_on {
            self.console.note("look.record.storage", "", &place);
        }
        let result = (self.around.keep_secret)(SecretFor::Storage, &kept);
        self.close_storage();
        match result {
            Err(reason) => self.tell(
                "The password could not be kept",
                &format!(
                    "Recordings are sent until this console closes. After that, type the \
                     password again. The reason: {reason}."
                ),
            ),
            Ok(()) if is_on && is_automatic => {
                self.toast(&format!("New recordings are now sent to {place} as well"));
            }
            Ok(()) if is_on => self.toast(&format!("Recordings can now be sent to {place}")),
            Ok(()) if was_on => self.toast("Recordings now stay here"),
            Ok(()) => {}
        }
    }

    fn leave_storage(&self) {
        let (work, form) = (&self.storage, self.window.get_storage_form());
        if form != *work.before.borrow() && work.asked.borrow().as_ref() != Some(&form) {
            work.asked.replace(Some(form));
            let text = "Your changes aren't saved. Cancel once more to drop them.";
            return self.window.set_problem(text.into());
        }
        self.close_storage();
    }

    fn close_storage(&self) {
        if self.storage.from_list.get() {
            self.window.invoke_open(SheetKind::Recordings);
        } else {
            self.close_sheet();
        }
    }

    // ---- From the list

    fn send_recordings(&self) {
        let ids: Vec<u64> = self.chosen_recordings().iter().map(|it| it.id).collect();
        if let Err(error) = self.console.send_recordings(&ids) {
            self.window.set_problem(format!("They can't be sent: {error}.").into());
        }
    }
}
