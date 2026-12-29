//! The report about what PCs are and have.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
};

use jiff::Timestamp;
use rw_proto::{Command, PublicKey, Reply, SystemReport};
use rw_report::to_workbook;
use tokio::task::spawn_blocking;

use crate::{
    app::{App, NewFile, list, on},
    room::natural,
    system_words::{self as words, Around, Page, Told},
    ui::SheetKind,
};

#[derive(Default)]
pub struct SystemWork {
    /// The PCs that were asked, by name.
    pcs: RefCell<Vec<PublicKey>>,
    heard: RefCell<HashMap<PublicKey, Result<Box<SystemReport>, String>>>,
    /// Answers from an earlier round come too late.
    round: Cell<u32>,
}

impl App {
    pub(crate) fn connect_system(self: &Rc<Self>) {
        on!(self, on_refresh_system() => |app| app.show_system());
        on!(self, on_ask_system() => |app| app.ask_for_reports());
        on!(self, on_save_system() => |app| app.save_system());
    }

    /// It is about the chosen PCs, or about everyone who is there.
    pub(crate) fn system_sheet_opening(&self) {
        let chosen: HashSet<_> = self.room.borrow().chosen().into_iter().collect();
        let settings = self.console.settings();
        let is_meant = |key: &PublicKey| {
            if chosen.is_empty() { self.console.role(key).is_some() } else { chosen.contains(key) }
        };
        let mut pcs: Vec<_> = settings.pcs.iter().filter(|pc| is_meant(&pc.key)).collect();
        pcs.sort_by(|one, other| natural(one.label(), other.label()));
        let names = pcs.iter().map(|pc| pc.label().into());
        let everyone = format!("All {} PCs", pcs.len()).into();
        let names = if pcs.len() > 1 {
            [everyone].into_iter().chain(names).collect()
        } else {
            names.collect()
        };
        self.window.set_system_pcs(list(names));
        *self.system.pcs.borrow_mut() = pcs.iter().map(|pc| pc.key).collect();
        self.window.set_system_pc(0);
        self.window.set_system_page(0);
        self.window.set_system_search("".into());
        self.ask_for_reports();
    }

    fn ask_for_reports(&self) {
        let work = &self.system;
        let round = work.round.get().wrapping_add(1);
        work.round.set(round);
        work.heard.borrow_mut().clear();
        // Each answer is shown as soon as it is there.
        for pc in work.pcs.borrow().iter() {
            self.gather(&[*pc], &Command::System, move |app, answers| {
                if app.system.round.get() != round {
                    return;
                }
                for (pc, answer) in answers {
                    let answer = answer.and_then(|reply| match reply {
                        Reply::System(report) => Ok(report),
                        _ => Err("the answer makes no sense".to_owned()),
                    });
                    app.system.heard.borrow_mut().insert(pc, answer);
                }
                if app.window.get_sheet() == SheetKind::System {
                    app.show_system();
                }
            });
        }
        self.show_system();
    }

    /// Those that the dialog shows: everyone who was asked, or only one of them.
    fn told_system(&self) -> Vec<Told> {
        let settings = self.console.settings();
        let labels: HashMap<_, _> = settings.pcs.iter().map(|pc| (pc.key, pc.label())).collect();
        let (pcs, heard) = (self.system.pcs.borrow(), self.system.heard.borrow());
        let told = pcs.iter().map(|pc| Told {
            label: labels.get(pc).copied().unwrap_or("A removed PC").to_owned(),
            answer: heard.get(pc).cloned(),
        });
        // "All" comes first in the list.
        match usize::try_from(self.window.get_system_pc()).ok().and_then(|at| at.checked_sub(1)) {
            Some(at) => told.skip(at).take(1).collect(),
            None => told.collect(),
        }
    }

    fn show_system(&self) {
        let window = &self.window;
        let told = self.told_system();
        let page = match window.get_system_page() {
            0 => Page::Overview,
            1 => Page::Programs,
            2 => Page::Network,
            _ => Page::Accounts,
        };
        let settings = self.console.settings();
        let cards = settings
            .pcs
            .iter()
            .flat_map(|pc| pc.cards.iter().map(|card| (*card, pc.label().to_owned())))
            .collect();
        let around = Around { now: Timestamp::now(), zone: &self.around.zone, cards: &cards };
        let view = words::view(&told, page, &window.get_system_search(), &around);
        window.set_system_titles(list(view.titles.iter().map(|title| (*title).into()).collect()));
        window.set_system_widths(list(view.widths));
        window.set_system_rows(list(view.lines.iter().map(words::Line::row).collect()));
        window.set_system_words(words::summary(&told, &around).into());
        window.set_system_empty(words::empty(&told, page).into());
        let (asked, heard) = (self.system.pcs.borrow().len(), self.system.heard.borrow());
        window.set_system_waiting(heard.len() < asked);
        window.set_system_has_answers(heard.values().any(Result::is_ok));
        window.set_problem(words::problem(&told).unwrap_or_default().into());
    }

    fn save_system(&self) {
        let tables = words::tables(&self.told_system());
        let now = Timestamp::now().to_zoned_datetime(self.around.zone.clone());
        let about = [
            ("PC report", format!("{} PCs", tables.first().map_or(0, |(_, pcs)| pcs.rows.len()))),
            ("As of", now.strftime("%-d %b %Y, %H:%M").to_string()),
        ];
        let (mailbox, zone) = (self.mailbox.clone(), self.around.zone.clone());
        let done = move |path: Option<PathBuf>| {
            let Some(path) = path else { return };
            mailbox.post(move |app| {
                let write = move || {
                    let tables: Vec<_> =
                        tables.iter().map(|(name, table)| (*name, table)).collect();
                    let bytes = to_workbook(&tables, &about, &zone);
                    std::fs::write(&path, bytes).map(|()| path).map_err(|error| error.to_string())
                };
                let work = async { spawn_blocking(write).await.map_err(|error| error.to_string()) };
                app.run(work, |app, saved| {
                    app.toast(&match saved.flatten() {
                        Ok(path) => format!("Saved {}", path.display()),
                        Err(reason) => format!("The report wasn't saved: {reason}"),
                    });
                });
            });
        };
        let name = format!("PC report {}.xlsx", now.strftime("%Y-%m-%d"));
        (self.around.ask_where)(NewFile::Workbook, name, Box::new(done));
    }
}
