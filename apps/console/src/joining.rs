//! Adding student PCs: the enrolment file, and finding the PCs that have it.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use jiff::Timestamp;
use rw_link::discover::{self, FoundPc};
use rw_proto::Role;
use rw_store::file_name;
use rw_student::DEFAULT_PORT;
use slint::{Model, SharedString};
use tokio::task::JoinSet;

use crate::{
    app::{App, NewFile, list, on, with_port},
    ui::{FoundPc as FoundView, SheetKind},
};

const SEARCH_TIME: Duration = Duration::from_secs(2);
/// While the dialog is open, PCs that have just been set up turn up by themselves.
const LOOK_AGAIN: Duration = Duration::from_secs(8);

impl App {
    pub(crate) fn connect_joining(self: &Rc<Self>) {
        on!(self, on_create_file(role, hours, pages, cameras) => |app| {
            app.create_file(role, hours, pages, cameras)
        });
        on!(self, on_add_address(text) => |app| app.add_address(&text));
        on!(self, on_add_found() => |app| app.add_found());
        on!(self, on_search_network() => |app| {
            let targets = (app.around.search_targets)();
            app.search(targets);
        });
    }

    pub(crate) fn joining_opening(self: &Rc<Self>) {
        self.window.set_saved_to(SharedString::new());
        self.window.set_found(list(Vec::new()));
        self.looked_for_pcs.set(None);
        self.joining_tick();
    }

    /// Looks for new PCs every few seconds, as long as they could join.
    pub(crate) fn joining_tick(self: &Rc<Self>) {
        if self.window.get_sheet() != SheetKind::AddPcs {
            return;
        }
        let targets = (self.around.search_targets)();
        let now = Timestamp::now();
        let can_join = self.console.settings().enrolments.iter().any(|file| file.expires > now);
        self.window.set_looking(can_join && !targets.is_empty());
        let is_time = self.looked_for_pcs.get().is_none_or(|last| last.elapsed() >= LOOK_AGAIN);
        if !self.window.get_looking() || !is_time || self.window.get_searching() {
            return;
        }
        self.looked_for_pcs.set(Some(Instant::now()));
        let key = self.console.public_key();
        let work = async move { discover::search(&key, &targets, SEARCH_TIME).await };
        self.run(work, |app, found| {
            // Whoever clicked on something meanwhile gets the answer to that.
            if let Ok(found) = found
                && !app.window.get_searching()
            {
                let new = app.new_ones(&found);
                if !new.is_empty() {
                    app.window.set_found(list(new));
                }
            }
        });
    }

    /// Adds all PCs that were found.
    fn add_found(self: &Rc<Self>) {
        self.window.set_problem(SharedString::new());
        self.window.set_searching(true);
        let found: Vec<FoundView> = self.window.get_found().iter().collect();
        let console = self.console.clone();
        let work = async move {
            let mut adding = JoinSet::new();
            for pc in found {
                let console = console.clone();
                adding.spawn(async move {
                    let added = console.add_by_address(pc.address.as_str()).await;
                    (pc, added.map_err(|error| error.to_string()))
                });
            }
            adding.join_all().await
        };
        self.run(work, |app, results| {
            app.window.set_searching(false);
            let failed = results.into_iter().filter_map(|(pc, added)| Some((pc, added.err()?)));
            let (left, reasons): (Vec<_>, Vec<_>) = failed.unzip();
            if let (Some(pc), Some(reason)) = (left.first(), reasons.first()) {
                let more = match left.len() - 1 {
                    0 => String::new(),
                    1 => " Neither could one more PC.".to_owned(),
                    more => format!(" Neither could {more} more PCs."),
                };
                let problem = format!("{} could not be added: {reason}.{more}", pc.name);
                app.window.set_problem(problem.into());
            }
            app.window.set_found(list(left));
        });
    }

    fn create_file(self: &Rc<Self>, role: i32, hours: i32, pages: bool, cameras: bool) {
        self.window.set_problem(SharedString::new());
        let role = match role {
            0 => Role::Viewer,
            2 => Role::Admin,
            _ => Role::Teacher,
        };
        let school = self.console.settings().school;
        let stem = if school.trim().is_empty() { "Roomwright" } else { school.trim() };
        let mailbox = self.mailbox.clone();
        let done = move |path: Option<PathBuf>| {
            if let Some(path) = path {
                mailbox.post(move |app| app.write_file(&path, role, hours, pages, cameras));
            }
        };
        let name = format!("{}.rwenrol", file_name(stem));
        (self.around.ask_where)(NewFile::Enrolment, name, Box::new(done));
    }

    fn write_file(&self, path: &Path, role: Role, hours: i32, pages: bool, cameras: bool) {
        let addresses = match self.console.listening() {
            Some(address) => {
                let own = (self.around.own_addresses)();
                own.into_iter().map(|own| format!("{own}:{}", address.port())).collect()
            }
            None => Vec::new(),
        };
        let written = self
            .console
            .create_enrolment(role, hours.max(1) as u32, addresses)
            .map_err(anyhow::Error::from)
            .and_then(|mut file| {
                file.may_note_pages = pages;
                file.may_ask_for_camera = cameras;
                Ok(std::fs::write(path, file.to_text()?)?)
            });
        match written {
            Ok(()) => self.window.set_saved_to(path.display().to_string().into()),
            Err(error) => {
                self.window.set_problem(format!("The file could not be saved: {error}.").into());
            }
        }
    }

    fn add_address(self: &Rc<Self>, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        self.window.set_problem(SharedString::new());
        if let Some(range) = discover::parse_range(text) {
            self.search(range.into_iter().map(|ip| SocketAddr::new(ip, DEFAULT_PORT)).collect());
            return;
        }
        let (address, typed) = (with_port(text), text.to_owned());
        self.window.set_searching(true);
        let console = self.console.clone();
        self.run(async move { console.add_by_address(address).await }, move |app, result| {
            app.window.set_searching(false);
            match result {
                Ok(()) => {
                    let found = app.window.get_found();
                    let left = found.iter().filter(|pc| pc.address != typed);
                    app.window.set_found(list(left.collect()));
                }
                Err(error) => {
                    app.window.set_problem(format!("{typed} could not be added: {error}.").into())
                }
            }
        });
    }

    fn search(self: &Rc<Self>, targets: Vec<SocketAddr>) {
        self.window.set_problem(SharedString::new());
        self.window.set_found(list(Vec::new()));
        self.window.set_searching(true);
        let key = self.console.public_key();
        let work = async move { discover::search(&key, &targets, SEARCH_TIME).await };
        self.run(work, |app, result| {
            app.window.set_searching(false);
            match result {
                Ok(found) => app.show_found(&found),
                Err(error) => {
                    app.window.set_problem(format!("The search failed: {error}.").into());
                }
            }
        });
    }

    /// Those that aren't in the room yet.
    fn new_ones(&self, found: &[FoundPc]) -> Vec<FoundView> {
        let settings = self.console.settings();
        let is_new = |pc: &&FoundPc| {
            let address = pc.address.to_string();
            !settings.pcs.iter().any(|known| known.address.as_ref() == Some(&address))
        };
        found
            .iter()
            .filter(is_new)
            .map(|pc| FoundView {
                name: pc.name.as_str().into(),
                address: pc.address.to_string().into(),
            })
            .collect()
    }

    fn show_found(&self, found: &[FoundPc]) {
        let new = self.new_ones(found);
        if new.is_empty() {
            self.window.set_problem(
                "No other PCs answered. Only PCs that have your enrolment file do. They must be \
                 switched on, and on the same network unless you type their address."
                    .into(),
            );
        }
        self.window.set_found(list(new));
    }
}
