//! Recording the students' screens, the list of recordings, and how they are made.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use jiff::Timestamp;
use rw_console::{
    RecordWhom, Recorded, RecordedAs, RecordingNow, RecordingSettings, SendState, save_as_mp4,
    save_as_wav,
};
use rw_proto::PublicKey;
use rw_record::{FilmError, RecordingKey};
use rw_store::{file_name, reserve_name};
use slint::{Model, ModelRc, SharedString, VecModel};
use tokio::task::spawn_blocking;

use crate::{
    app::{App, Mailbox, NewFile, list, on},
    files::Wanted,
    lesson::NOBODY,
    player::{Player, Reading},
    recording_form::{self, Draft, Problem},
    recording_words::{self, began},
    room::Room,
    storage_form,
    times::{TypedTime, in_rows},
    ui::{PlayerWindow, RecordingRow, SheetKind, TapeState, TimeRow},
};

/// Keeps a key for new recordings where only this user can read it.
pub type KeepKey = Box<dyn Fn(&RecordingKey) -> Result<(), String>>;

/// What the windows about recordings are about.
#[derive(Default)]
pub(crate) struct RecordWork {
    now: RefCell<HashMap<PublicKey, RecordingNow>>,
    /// The problem that was told last, so that it's told once.
    problem: RefCell<Option<String>>,

    /// Every recording, the newest first.
    all: RefCell<Vec<Recorded>>,
    search: RefCell<String>,
    /// The numbers of those in the list, in its order.
    shown: RefCell<Vec<u64>>,
    chosen: RefCell<HashSet<u64>>,
    /// One of them is on its way to the storage.
    is_going: Cell<bool>,
    rows: Rc<VecModel<RecordingRow>>,

    /// Whose screens can be chosen in the settings, in the order of the dialog.
    people: RefCell<Vec<RecordWhom>>,
    times: Rc<VecModel<TimeRow>>,
    before: RefCell<Draft>,
    asked: RefCell<Option<Draft>>,
    /// The settings were opened from the list, so they lead back to it.
    from_list: Cell<bool>,

    /// How many copies are being written, and whether they should stop.
    copies: Cell<usize>,
    stop: Arc<AtomicBool>,
    player: RefCell<Option<Rc<Player>>>,
}

impl Drop for RecordWork {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// What is copied: a recording from the list, or a file from anywhere.
enum Original {
    Listed(u64),
    File(PathBuf),
    Conversation(PathBuf),
}

/// What a copy of it is, and how such a file ends.
fn kind_of_copy(has_voices: bool) -> (NewFile, &'static str) {
    if has_voices { (NewFile::Voices, "wav") } else { (NewFile::Film, "mp4") }
}

impl App {
    pub(crate) fn connect_recording(self: &Rc<Self>) {
        let (window, work) = (&self.window, &self.recording);
        window.set_recordings(ModelRc::from(work.rows.clone()));
        window.set_record_times(ModelRc::from(work.times.clone()));
        window.set_record_paces(names(recording_form::paces()));
        window.set_record_sizes(names(recording_form::sizes()));
        on!(self, on_toggle_record() => |app| app.toggle_record());
        on!(self, on_stop_recording() => |app| app.stop_recording());

        on!(self, on_find_recordings(text) => |app| {
            app.recording.search.replace(text.into());
            app.list_recordings();
        });
        on!(self, on_choose_recording(row) => |app| app.choose_recording(row));
        on!(self, on_play_recording(row) => |app| app.play_recording(row));
        on!(self, on_open_recording() => |app| app.open_recording());
        on!(self, on_show_recording() => |app| app.show_recording_folder());
        on!(self, on_copy_recordings() => |app| app.copy_recordings());
        on!(self, on_delete_recordings() => |app| app.delete_recordings());

        on!(self, on_add_record_time() => |app| {
            app.recording.times.push(TypedTime::default().as_row());
        });
        on!(self, on_take_record_time_out(index) => |app| {
            let index = index as usize;
            if index < app.recording.times.row_count() {
                app.recording.times.remove(index);
            }
        });
        on!(self, on_choose_record_folder() => |app| app.choose_record_folder());
        on!(self, on_save_record_settings(password, again) => |app| {
            app.save_record_settings(&password, &again);
        });
        on!(self, on_leave_record_settings() => |app| app.leave_record_settings());
    }

    pub(crate) fn recording_sheet_opening(&self, kind: SheetKind) {
        match kind {
            SheetKind::Recordings => {
                self.recording.search.take();
                self.recording.chosen.take();
                if self.recording.copies.get() == 0 {
                    self.window.set_recordings_note(SharedString::new());
                }
                self.read_recordings();
            }
            SheetKind::RecordSettings => {
                let from_list = self.window.get_sheet() == SheetKind::Recordings;
                self.recording.from_list.set(from_list);
                self.fill_record_settings();
            }
            _ => {}
        }
    }

    // ---- Recording

    /// Something about the recordings under way has changed.
    pub(crate) fn recording_changed(&self) {
        let now = self.console.recording_now();
        let problem = now.values().find_map(|now| now.problem.clone());
        if self.recording.problem.replace(problem.clone()) != problem
            && let Some(reason) = problem
        {
            self.toast(&format!("Nothing is recorded there right now: {reason}"));
        }
        let tapes = now.iter().map(|(pc, now)| (*pc, recording_words::state(now))).collect();
        self.recording.now.replace(now);
        self.room.borrow_mut().set_tapes(tapes);
        self.redraw();
        if self.window.get_sheet() == SheetKind::Recordings {
            self.read_recordings();
        }
    }

    /// Whether every one of these screens is recorded, or will be. While nobody can be
    /// reached, it is enough if one is, so that this can be stopped.
    pub(crate) fn is_recorded(&self, room: &Room, audience: &[PublicKey]) -> bool {
        let has_tape = |pc: &PublicKey| room.tape(pc) != TapeState::None;
        match audience {
            [] => room.viewers().iter().any(has_tape),
            all => all.iter().all(has_tape),
        }
    }

    /// Fills in what the edge of the window and the dialog say.
    pub(crate) fn show_recording(&self, room: &Room) {
        let named = self.recorded_by_name(room);
        let (chip, warns) = recording_words::chip(&named);
        self.window.set_record_chip(chip.into());
        self.window.set_record_warns(warns);
        let sentence = recording_words::sentence(&named, Timestamp::now(), &self.around.zone);
        self.window.set_recording_now(sentence.into());
    }

    /// Everyone who is recorded, in the order of the room.
    fn recorded_by_name(&self, room: &Room) -> Vec<(String, RecordingNow)> {
        let now = self.recording.now.borrow();
        room.everyone().filter_map(|pc| Some((room.label(&pc), now.get(&pc)?.clone()))).collect()
    }

    fn toggle_record(&self) {
        let (audience, viewers, is_on) = {
            let room = self.room.borrow();
            let audience = room.audience();
            let is_on = self.is_recorded(&room, &audience);
            (audience, room.viewers(), is_on)
        };
        self.record(if is_on { &viewers } else { &audience }, !is_on);
    }

    pub(crate) fn toggle_record_of(&self, pc: PublicKey) {
        let is_on = self.room.borrow().tape(&pc) != TapeState::None;
        self.record(&[pc], !is_on);
    }

    fn record(&self, pcs: &[PublicKey], on: bool) {
        let (pcs, who) = {
            let room = self.room.borrow();
            let is_news = |pc: &PublicKey| (room.tape(pc) == TapeState::None) == on;
            let pcs: Vec<PublicKey> = pcs.iter().copied().filter(is_news).collect();
            let who = match pcs.as_slice() {
                [only] => room.label(only),
                many => format!("{} students", many.len()),
            };
            (pcs, who)
        };
        if pcs.is_empty() {
            return self.toast(NOBODY);
        }
        self.console.record(&pcs, on);
        self.recording_changed();
        self.toast(&match on {
            true if pcs.len() == 1 => format!("Recording {who}. A banner on the screen says so"),
            true => format!("Recording {who}. Banners on their screens say so"),
            false => format!("Stopped recording {who}"),
        });
    }

    fn stop_recording(&self) {
        let pcs: Vec<PublicKey> = self.recording.now.borrow().keys().copied().collect();
        self.console.record(&pcs, false);
        self.recording_changed();
    }

    // ---- The list

    fn read_recordings(&self) {
        match self.console.recordings() {
            Ok(all) => {
                self.recording.all.replace(all);
            }
            Err(error) => {
                self.window.set_problem(format!("The list can't be read: {error}.").into());
            }
        }
        self.list_recordings();
    }

    /// Shows the recordings that match what is looked for.
    fn list_recordings(&self) {
        let sending = self.console.sending();
        let (work, zone, at) = (&self.recording, &self.around.zone, Timestamp::now());
        let (all, now, search) = (work.all.borrow(), work.now.borrow(), work.search.borrow());
        let shown: Vec<&Recorded> =
            all.iter().filter(|it| recording_words::matches(it, &search, zone)).collect();
        let mut chosen = work.chosen.borrow_mut();
        // Nothing happens to one that can't be seen.
        chosen.retain(|id| shown.iter().any(|it| it.id == *id));
        let rows: Vec<RecordingRow> = shown
            .iter()
            .map(|it| {
                let now = now.get(&PublicKey(it.entry.pc));
                let state = sending.states.get(&it.id);
                recording_words::row(it, now, state, chosen.contains(&it.id), at, zone)
            })
            .collect();
        crate::app::show(&work.rows, rows);
        let is_running = |id: &u64| shown.iter().any(|it| it.id == *id && it.is_running);
        self.window.set_recordings_count(all.len() as i32);
        self.window.set_recordings_chosen(chosen.len() as i32);
        self.window.set_recordings_running(chosen.iter().any(is_running));
        work.shown.replace(shown.iter().map(|it| it.id).collect());

        let is_going = sending.states.values().any(|it| matches!(it, SendState::Going { .. }));
        work.is_going.set(is_going);
        self.window.set_has_storage(sending.is_on);
        let place = self.console.settings().sending.storage.place();
        let is_missing = |id: &u64| match sending.states.get(id) {
            Some(SendState::Sent { place: there, .. }) => *there != place,
            state => state.is_none(),
        };
        self.window.set_recordings_here(chosen.iter().any(is_missing));
        let (text, warns) = storage_form::sentence(&sending, &place, at, zone);
        self.window.set_storage_now(text.into());
        self.window.set_storage_warns(warns);
    }

    /// Some are on their way to the storage, or have arrived.
    pub(crate) fn recordings_moved(&self) {
        if self.window.get_sheet() == SheetKind::Recordings {
            self.list_recordings();
        }
    }

    /// Once a second: those that are being written grow, and others are sent.
    pub(crate) fn recordings_tick(&self) {
        let is_open = self.window.get_sheet() == SheetKind::Recordings;
        let is_moving = self.recording.is_going.get() || !self.recording.now.borrow().is_empty();
        if is_open && is_moving {
            self.recording.now.replace(self.console.recording_now());
            self.list_recordings();
        }
    }

    fn listed(&self, row: i32) -> Option<Recorded> {
        let id = *self.recording.shown.borrow().get(usize::try_from(row).ok()?)?;
        self.recording.all.borrow().iter().find(|recorded| recorded.id == id).cloned()
    }

    /// Those that are chosen, in the order of the list.
    pub(crate) fn chosen_recordings(&self) -> Vec<Recorded> {
        let chosen = self.recording.chosen.borrow();
        let all = self.recording.all.borrow();
        all.iter().filter(|recorded| chosen.contains(&recorded.id)).cloned().collect()
    }

    fn choose_recording(&self, row: i32) {
        let Some(recorded) = self.listed(row) else { return };
        {
            let mut chosen = self.recording.chosen.borrow_mut();
            if !chosen.remove(&recorded.id) {
                chosen.insert(recorded.id);
            }
        }
        self.list_recordings();
    }

    fn show_recording_folder(&self) {
        let chosen = self.chosen_recordings();
        let folder = match chosen.first().map(|recorded| &recorded.entry) {
            Some(entry) if entry.what == RecordedAs::Pictures => entry.path.clone(),
            Some(entry) => entry.path.parent().map(Path::to_owned).unwrap_or_default(),
            None => self.console.recording_folder(),
        };
        if let Err(problem) = (self.around.show_folder)(&folder) {
            let folder = folder.display();
            self.window.set_problem(format!("{folder} can't be shown: {problem}.").into());
        }
    }

    fn delete_recordings(&self) {
        let chosen = self.chosen_recordings();
        self.with_player(|player| {
            if chosen.iter().any(|recorded| player.is_showing(&recorded.entry.path)) {
                player.close();
            }
        });
        let console = self.console.clone();
        let count = chosen.len();
        let delete = move || {
            let failed = chosen.into_iter().filter_map(|recorded| {
                let error = console.delete_recording(recorded.id).err()?;
                Some((recorded.entry.name, error.to_string()))
            });
            failed.collect::<Vec<_>>()
        };
        self.run(async { spawn_blocking(delete).await.unwrap_or_default() }, move |app, failed| {
            app.read_recordings();
            let deleted = count - failed.len();
            app.window.set_problem(match failed.first() {
                None => SharedString::new(),
                Some((name, reason)) => {
                    let others = match failed.len() {
                        1 => String::new(),
                        count => format!(" and {} others", count - 1),
                    };
                    format!("{name}{others} couldn't be deleted: {reason}.").into()
                }
            });
            app.window.set_recordings_note(match deleted {
                0 => SharedString::new(),
                1 => "Deleted 1 recording.".into(),
                count => format!("Deleted {count} recordings.").into(),
            });
        });
    }

    // ---- Watching

    fn play_recording(self: &Rc<Self>, row: i32) {
        if let Some(Recorded { entry, .. }) = self.listed(row) {
            let (name, began) = (Some(entry.name), Some(entry.began));
            self.watch(Reading { path: entry.path, name, began });
        }
    }

    /// Lets the teacher pick one that isn't in the list, for example from another PC.
    fn open_recording(&self) {
        let mailbox = self.mailbox.clone();
        let done = move |paths: Vec<PathBuf>| {
            if let Some(path) = paths.into_iter().next() {
                mailbox.post(move |app| app.watch(Reading { path, name: None, began: None }));
            }
        };
        (self.around.ask_which)(Wanted::Recording, Box::new(done));
    }

    fn watch(self: &Rc<Self>, reading: Reading) {
        let player = self.recording.player.borrow().clone();
        let player = match player.map_or_else(|| Player::open(self).map(Rc::new), Ok) {
            Ok(player) => player,
            Err(error) => {
                let reason = format!("The reason: {error}.");
                return self.tell("The window could not be opened", &reason);
            }
        };
        self.recording.player.replace(Some(Rc::clone(&player)));
        if let Err(reason) = player.watch(self, reading) {
            self.window.set_problem(format!("It can't be shown: {reason}.").into());
        }
    }

    /// Does something with the window for recordings if it is open.
    pub(crate) fn with_player(&self, action: impl FnOnce(&Player)) {
        let player = self.recording.player.borrow().clone();
        if let Some(player) = player.filter(|player| player.is_open()) {
            action(&player);
        }
    }

    /// The window for recordings, if it is open.
    pub fn player_window(&self) -> Option<PlayerWindow> {
        let player = self.recording.player.borrow();
        player.as_ref().filter(|player| player.is_open()).map(|player| player.window())
    }

    /// The window for recordings, also if it is only waiting to be used again.
    pub(crate) fn any_player_window(&self) -> Option<PlayerWindow> {
        self.recording.player.borrow().as_ref().map(|player| player.window())
    }

    /// A password that was typed for one recording also opens others until the console
    /// closes.
    pub(crate) fn remember_key(&self, key: RecordingKey) {
        self.console.remember_recording_key(key);
    }

    // ---- Copies

    fn copy_recordings(&self) {
        let chosen = self.chosen_recordings();
        let zone = self.around.zone.clone();
        let name = move |recorded: &Recorded| {
            let day = began(recorded).to_zoned_datetime(zone.clone());
            let day = day.strftime("%Y-%m-%d %H.%M");
            let (_, ending) = kind_of_copy(recorded.entry.what == RecordedAs::Voices);
            format!("{} {day}.{ending}", file_name(&recorded.entry.name))
        };
        let mailbox = self.mailbox.clone();
        match chosen.as_slice() {
            [] => {}
            [only] => {
                let (id, name) = (only.id, name(only));
                let (kind, _) = kind_of_copy(only.entry.what == RecordedAs::Voices);
                let done = move |path: Option<PathBuf>| {
                    if let Some(path) = path {
                        mailbox.post(move |app| app.copy(vec![(Original::Listed(id), path)]));
                    }
                };
                (self.around.ask_where)(kind, name, Box::new(done));
            }
            many => {
                let many: Vec<_> = many.iter().map(|one| (one.id, name(one))).collect();
                let done = move |folders: Vec<PathBuf>| {
                    let Some(folder) = folders.into_iter().next() else { return };
                    // Two of them may have begun in the same minute.
                    let free = |(id, name)| {
                        let path = reserve_name(&folder.join(name)).ok()?;
                        Some((Original::Listed(id), path))
                    };
                    let count = many.len();
                    let copies: Vec<_> = many.into_iter().filter_map(free).collect();
                    mailbox.post(move |app| match copies.len() == count {
                        true => app.copy(copies),
                        false => {
                            for (_, to) in &copies {
                                let _ = std::fs::remove_file(to);
                            }
                            let text = format!("Nothing can be saved in {}.", folder.display());
                            app.window.set_problem(text.into());
                        }
                    });
                };
                (self.around.ask_which)(Wanted::Copies, Box::new(done));
            }
        }
    }

    /// The same for the one that is being watched.
    pub(crate) fn copy_file(&self, path: &Path, name: &str, has_voices: bool) {
        let all = self.console.recordings().unwrap_or_default();
        let listed = all.into_iter().find(|recorded| recorded.entry.path == path);
        let original = match listed {
            Some(recorded) => Original::Listed(recorded.id),
            None if has_voices => Original::Conversation(path.to_owned()),
            None => Original::File(path.to_owned()),
        };
        let mailbox = self.mailbox.clone();
        let done = move |path: Option<PathBuf>| {
            if let Some(path) = path {
                mailbox.post(move |app| app.copy(vec![(original, path)]));
            }
        };
        let (kind, ending) = kind_of_copy(has_voices);
        let name = format!("{}.{ending}", file_name(name));
        (self.around.ask_where)(kind, name, Box::new(done));
    }

    /// Writes copies one after the other, and says how far it is.
    fn copy(&self, copies: Vec<(Original, PathBuf)>) {
        let work = &self.recording;
        work.copies.set(work.copies.get() + 1);
        self.window.set_problem(SharedString::new());
        let (console, mailbox) = (self.console.clone(), self.mailbox.clone());
        let stop = Arc::clone(&work.stop);
        let write = move || {
            let count = copies.len();
            let mut failed = None;
            let mut last = PathBuf::new();
            for (index, (original, to)) in copies.into_iter().enumerate() {
                let progress = tell_progress(&mailbox, Arc::clone(&stop), &to, index, count);
                let copied = match &original {
                    Original::Listed(id) => console.copy_recording(*id, &to, progress),
                    Original::File(path) => {
                        save_as_mp4(path, &console.recording_keys(), &to, progress)
                    }
                    Original::Conversation(path) => {
                        save_as_wav(path, &console.recording_keys(), &to, progress)
                    }
                };
                if !matches!(copied, Ok(true)) && count > 1 {
                    // It only kept the name free.
                    let _ = std::fs::remove_file(&to);
                }
                if let Err(error) = copied {
                    failed.get_or_insert((to.clone(), reason(&error)));
                }
                last = to;
            }
            (count, last, failed)
        };
        self.run(async { spawn_blocking(write).await }, |app, written| {
            let work = &app.recording;
            work.copies.set(work.copies.get().saturating_sub(1));
            app.window.set_recordings_note(SharedString::new());
            let Ok((count, last, failed)) = written else { return };
            let name =
                |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let text = match failed {
                Some((path, reason)) => format!("{} wasn't saved: {reason}", name(&path)),
                None if count == 1 => format!("Saved {}", last.display()),
                None => {
                    let folder = last.parent().unwrap_or(&last);
                    format!("Saved {count} recordings in {}", folder.display())
                }
            };
            app.toast(&text);
            app.with_player(|player| player.toast(&text));
        });
    }

    /// What is still being saved, for whoever wants to close the program.
    pub(crate) fn unfinished_copies(&self) -> Option<&'static str> {
        (self.recording.copies.get() > 0).then_some("A copy of a recording is still being saved.")
    }

    // ---- How recordings are made

    /// Tells at the start that Windows can't open the kept key any more.
    pub fn ask_for_password_again(&self) {
        self.tell(
            "Type the password for recordings again",
            "Windows can't read the password that is kept here any more, so encrypted recordings \
             can't be made. Choose “How to record…” in the Class menu to type one. Recordings from \
             before open with the password they were made with.",
        );
    }

    fn fill_record_settings(&self) {
        let (window, work) = (&self.window, &self.recording);
        let settings = self.console.settings().recording;
        let (groups, chosen) = {
            let room = self.room.borrow();
            (room.groups(), room.chosen())
        };
        let people = recording_form::people(&groups, &chosen, &settings.whom);
        let (people, labels): (Vec<_>, Vec<_>) = people.into_iter().unzip();
        let draft = Draft::of(&settings, &people);
        window.set_record_people(names(labels));
        window.set_record_form(draft.form.clone());
        window.set_record_tab(0);
        window.set_record_password(self.console.has_recording_key());
        let usual = RecordingSettings { folder: None, ..settings };
        window.set_record_folder(self.console.folder_for(&usual).display().to_string().into());
        work.times.set_vec(draft.times.iter().map(TypedTime::as_row).collect::<Vec<_>>());
        work.people.replace(people);
        work.before.replace(draft);
        work.asked.take();
    }

    fn record_draft(&self) -> Draft {
        let times = in_rows(&self.recording.times);
        Draft { form: self.window.get_record_form(), times }
    }

    fn leave_record_settings(&self) {
        let (work, draft) = (&self.recording, self.record_draft());
        if draft != *work.before.borrow() && work.asked.borrow().as_ref() != Some(&draft) {
            work.asked.replace(Some(draft));
            let text = "Your changes aren't saved. Cancel once more to drop them.";
            return self.window.set_problem(text.into());
        }
        self.close_record_settings();
    }

    fn close_record_settings(&self) {
        if self.recording.from_list.get() {
            self.window.invoke_open(SheetKind::Recordings);
        } else {
            self.close_sheet();
        }
    }

    fn choose_record_folder(&self) {
        let mailbox = self.mailbox.clone();
        let done = move |folders: Vec<PathBuf>| {
            let Some(folder) = folders.into_iter().next() else { return };
            mailbox.post(move |app| {
                let mut form = app.window.get_record_form();
                form.folder = folder.display().to_string().into();
                app.window.set_record_form(form);
            });
        };
        (self.around.ask_which)(Wanted::RecordingFolder, Box::new(done));
    }

    fn save_record_settings(&self, password: &str, again: &str) {
        let has_one = self.console.has_recording_key();
        let draft = self.record_draft();
        let read = draft.read(&self.recording.people.borrow()).and_then(|settings| {
            let new = recording_form::read_password(&settings, has_one, password, again)?;
            let new = new.map(|new| zeroize::Zeroizing::new(new.to_owned()));
            Ok((settings, new))
        });
        let (settings, password) = match read {
            Ok(read) => read,
            Err(Problem { tab, text }) => {
                self.window.set_record_tab(tab as i32);
                return self.window.set_problem(text.into());
            }
        };
        let Some(password) = password else { return self.keep_record_settings(settings) };
        // Making a password hard to guess takes a moment.
        let make = async move {
            let make = move || RecordingKey::new(&password).map_err(|error| error.to_string());
            spawn_blocking(make).await.map_err(|error| error.to_string()).flatten()
        };
        self.run(make, |app, key| {
            let kept = key.and_then(|key| (app.around.keep_key)(&key).map(|()| key));
            match kept {
                Ok(key) => {
                    app.console.set_recording_keys(Some(key), app.console.recording_keys());
                    app.keep_record_settings(settings);
                }
                Err(reason) => {
                    let text = format!("The password could not be saved: {reason}.");
                    app.window.set_problem(text.into());
                }
            }
        });
    }

    fn keep_record_settings(&self, settings: RecordingSettings) {
        if let Err(error) = self.console.set_recording(settings) {
            let text = format!("The settings could not be saved: {error}.");
            return self.window.set_problem(text.into());
        }
        self.recording_changed();
        self.close_record_settings();
        // A folder in the network can take long to answer.
        let folder = self.console.recording_folder();
        let check = move || (std::fs::create_dir_all(&folder).err(), folder);
        self.run(async { spawn_blocking(check).await }, |app, checked| {
            if let Ok((Some(error), folder)) = checked {
                let folder = folder.display();
                app.toast(&format!("Nothing can be saved in {folder} right now: {error}"));
            }
        });
    }
}

/// Tells the window how far a copy is, and the copy when it has to stop.
fn tell_progress(
    mailbox: &Mailbox,
    stop: Arc<AtomicBool>,
    to: &Path,
    index: usize,
    count: usize,
) -> impl FnMut(f32) -> bool + use<> {
    let name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (mailbox, mut told) = (mailbox.clone(), None);
    move |done| {
        let percent = (done * 100.0) as u32;
        if told.replace(percent) != Some(percent) {
            let which =
                if count > 1 { format!(" ({} of {count})", index + 1) } else { String::new() };
            let text = format!("Saving {name}{which}: {percent}%");
            mailbox.post(move |app| app.window.set_recordings_note(text.into()));
        }
        !stop.load(Ordering::Relaxed)
    }
}

fn reason(error: &FilmError) -> String {
    match error {
        FilmError::Locked(_) => {
            "it is encrypted with another password. Open it once, and type that".to_owned()
        }
        error => error.to_string(),
    }
}

fn names<T: Into<SharedString>>(names: Vec<T>) -> ModelRc<SharedString> {
    list(names.into_iter().map(Into::into).collect())
}
