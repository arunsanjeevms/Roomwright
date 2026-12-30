//! The hardware of the PCs: the alarm when some of it goes missing, and the list of it.

use std::{cell::RefCell, collections::HashSet, path::PathBuf, rc::Rc};

use jiff::Timestamp;
use rw_proto::{Command, EquipmentCommand, Loss, Part, PublicKey};
use rw_report::{to_csv, to_xlsx};
use tokio::task::spawn_blocking;

use crate::{
    app::{App, NewFile, list, not_done, on},
    equipment_words::{self as words, Line, Page, Told},
    room::natural,
    ui::{PartDeed, SheetKind},
    workplaces,
};

/// What went missing from one PC.
type Losses = (PublicKey, Vec<(Part, Loss)>);

#[derive(Default)]
pub struct EquipmentWork {
    /// What has gone missing since the teacher last looked.
    news: RefCell<Vec<Losses>>,
    /// Missing parts that have turned up in another PC, in words: all of them, and those
    /// that the teacher hasn't been told about.
    turned_up: RefCell<HashSet<String>>,
    turned_up_now: RefCell<Vec<String>>,
    /// The PCs that the dialog is about. Empty for all.
    only: RefCell<HashSet<PublicKey>>,
    lines: RefCell<Vec<Line>>,
}

impl App {
    pub(crate) fn connect_equipment(self: &Rc<Self>) {
        on!(self, on_see_alarm() => |app| app.see_alarm());
        on!(self, on_hide_alarm() => |app| app.hide_alarm());
        on!(self, on_refresh_equipment() => |app| app.show_equipment());
        on!(self, on_equipment_of_all() => |app| app.equipment_of_all());
        on!(self, on_change_equipment(row) => |app| app.change_equipment(row));
        on!(self, on_accept_equipment() => |app| app.accept_equipment());
        on!(self, on_save_equipment() => |app| app.save_equipment());
        on!(self, on_equipment_sound_changed(on) => |app| {
            app.change_settings(|settings| settings.view.alarm_sound = on);
        });
    }

    /// Marks the desks of PCs that have something missing, as far as this console knows.
    pub(crate) fn mark_missing(&self) {
        let mut room = self.room.borrow_mut();
        self.console.each_equipment(|pc, known| {
            room.set_gone(pc, known);
        });
    }

    /// What was known when the program started is no news.
    pub(crate) fn equipment_so_far(&self) {
        *self.equipment.turned_up.borrow_mut() = self.turned_up().into_iter().collect();
    }

    fn turned_up(&self) -> Vec<String> {
        // Usually nothing is missing at all.
        if !self.room.borrow().misses_something() {
            return Vec::new();
        }
        let everyone = self.everyone();
        let moved = words::moved(&everyone);
        everyone.iter().filter_map(|told| words::turned_up(told, &moved)).collect()
    }

    /// Whether a missing part has turned up in another PC since the last time.
    fn look_for_missing_parts(&self) -> bool {
        let found = self.turned_up();
        let work = &self.equipment;
        let (mut before, mut now) = (work.turned_up.borrow_mut(), work.turned_up_now.borrow_mut());
        now.retain(|words| found.contains(words));
        let new = found.iter().filter(|words| !before.contains(*words)).cloned();
        let count = now.len();
        now.extend(new);
        *before = found.into_iter().collect();
        now.len() > count
    }

    /// A PC has told what it has. `lost` is what this console didn't know to be missing.
    pub(crate) fn equipment_changed(&self, pc: PublicKey, lost: &[(Part, Loss)]) {
        if let Some(known) = self.console.equipment(&pc) {
            let is_news = self.room.borrow_mut().set_gone(&pc, &known);
            if is_news {
                self.redraw();
            }
            // Nobody has to be told any more about what is back in its place.
            let mut news = self.equipment.news.borrow_mut();
            for (_, parts) in news.iter_mut().filter(|(of, _)| *of == pc) {
                parts.retain(|(part, loss)| known.state.missing().any(|it| it == (part, loss)));
            }
            news.retain(|(_, parts)| !parts.is_empty());
        }
        if !lost.is_empty() {
            {
                let mut news = self.equipment.news.borrow_mut();
                match news.iter_mut().find(|(of, _)| *of == pc) {
                    Some((_, parts)) => parts.extend_from_slice(lost),
                    None => news.push((pc, lost.to_vec())),
                }
            }
        }
        let has_turned_up = self.look_for_missing_parts();
        if (has_turned_up || !lost.is_empty()) && self.console.settings().view.alarm_sound {
            (self.around.sound_alarm)();
        }
        self.show_alarm();
        if self.window.get_sheet() == SheetKind::Equipment {
            self.show_equipment();
        }
    }

    fn show_alarm(&self) {
        let news: Vec<_> = {
            let room = self.room.borrow();
            let news = self.equipment.news.borrow();
            news.iter().map(|(pc, lost)| (room.name_of_pc(pc), lost.clone())).collect()
        };
        let found = self.equipment.turned_up_now.borrow().last().map(|words| format!("{words}."));
        let words =
            found.unwrap_or_else(|| words::alarm(&news, Timestamp::now(), &self.around.zone));
        if self.window.get_alarm() != words.as_str() {
            self.window.set_alarm(words.into());
        }
    }

    fn hide_alarm(&self) {
        self.equipment.news.borrow_mut().clear();
        self.equipment.turned_up_now.borrow_mut().clear();
        self.show_alarm();
    }

    fn see_alarm(&self) {
        self.hide_alarm();
        self.window.invoke_open(SheetKind::Equipment);
        // It opens with the desks that are chosen, but the alarm may be about others.
        self.equipment_of_all();
    }

    fn equipment_of_all(&self) {
        self.equipment.only.borrow_mut().clear();
        self.show_equipment();
    }

    pub(crate) fn equipment_sheet_opening(&self) {
        let chosen = self.room.borrow().chosen();
        *self.equipment.only.borrow_mut() = chosen.into_iter().collect();
        self.window.set_equipment_page(0);
        self.window.set_equipment_search("".into());
        self.window.set_equipment_sound(self.console.settings().view.alarm_sound);
        self.show_equipment();
        // What has just been plugged in or out is there in a moment.
        let online: Vec<_> = self.told().iter().filter(|it| it.is_online).map(|it| it.pc).collect();
        for pc in &online {
            self.console.send(pc, &Command::Equipment(EquipmentCommand::Look));
        }
    }

    /// The PCs that the dialog is about.
    fn told(&self) -> Vec<Told> {
        // Whoever works on a server has its hardware.
        let only =
            workplaces::machines(&self.console.settings().pcs, &self.equipment.only.borrow());
        let is_meant = |told: &Told| only.is_empty() || only.contains(&told.pc);
        self.everyone().into_iter().filter(is_meant).collect()
    }

    /// All PCs, in the order of their names.
    fn everyone(&self) -> Vec<Told> {
        let settings = self.console.settings();
        let room = self.room.borrow();
        let mut told: Vec<Told> = settings
            .pcs
            .iter()
            .filter(|pc| pc.server.is_none())
            .map(|pc| Told {
                pc: pc.key,
                label: pc.label().to_owned(),
                pc_name: room.name_of_pc(&pc.key),
                own_name: pc.name.clone(),
                is_online: self.console.role(&pc.key).is_some(),
                known: self.console.equipment(&pc.key),
            })
            .collect();
        told.sort_by(|a, b| natural(&a.label, &b.label));
        told
    }

    fn show_equipment(&self) {
        let window = &self.window;
        let told = self.told();
        let page = match window.get_equipment_page() {
            0 => Page::Missing,
            1 => Page::Everything,
            _ => Page::Past,
        };
        let search = window.get_equipment_search();
        let moved = words::moved(&self.everyone());
        let lines = words::lines(&told, &moved, page, &search, Timestamp::now(), &self.around.zone);
        window.set_equipment(list(lines.iter().map(|line| line.view.clone()).collect()));
        self.equipment.lines.replace(lines);
        window.set_equipment_words(words::summary(&told).into());
        window.set_equipment_question(words::question(&words::out_of_date(&told)).into());
        let is_part = !self.equipment.only.borrow().is_empty();
        window.set_equipment_scope(match told.as_slice() {
            [only] if is_part => format!("This is about {} only.", only.pc_name).into(),
            many if is_part => format!("This is about the {} chosen PCs.", many.len()).into(),
            _ => "".into(),
        });
        window.set_problem(words::problem(&told).unwrap_or_default().into());
    }

    fn tell_equipment(&self, pcs: &[PublicKey], command: EquipmentCommand, done: String) {
        self.ask_each(pcs, &Command::Equipment(command), move |app, failed| {
            app.toast(&if failed.is_empty() { done } else { not_done(&failed) });
        });
    }

    fn change_equipment(&self, row: i32) {
        let (pc, command, done) = {
            let lines = self.equipment.lines.borrow();
            let Some(line) = usize::try_from(row).ok().and_then(|row| lines.get(row)) else {
                return;
            };
            let Some(part) = line.part.clone() else { return };
            let name = part.name.clone();
            let pc = self.room.borrow().name_of_pc(&line.pc);
            match line.view.deed {
                PartDeed::Add => {
                    let done = format!("{name} belongs to {pc} now");
                    (line.pc, EquipmentCommand::Add(vec![part]), done)
                }
                PartDeed::Remove => {
                    let done = format!("{name} is off the list of {pc}");
                    (line.pc, EquipmentCommand::Remove(vec![part]), done)
                }
                PartDeed::None => return,
            }
        };
        self.tell_equipment(&[pc], command, done);
    }

    fn accept_equipment(&self) {
        let told = self.told();
        let pcs: Vec<_> = words::out_of_date(&told).iter().map(|told| told.pc).collect();
        let done = match pcs.len() {
            1 => "The list is up to date".to_owned(),
            many => format!("The lists of {many} PCs are up to date"),
        };
        self.tell_equipment(&pcs, EquipmentCommand::AsItIs, done);
    }

    fn save_equipment(&self) {
        let table = words::table(&self.told());
        let now = Timestamp::now().to_zoned_datetime(self.around.zone.clone());
        let about = [
            ("Equipment", words::summary(&self.told())),
            ("As of", now.strftime("%-d %b %Y, %H:%M").to_string()),
        ];
        let (mailbox, zone) = (self.mailbox.clone(), self.around.zone.clone());
        let done = move |path: Option<PathBuf>| {
            let Some(path) = path else { return };
            mailbox.post(move |app| {
                let write = move || {
                    let is_csv =
                        path.extension().is_some_and(|end| end.eq_ignore_ascii_case("csv"));
                    let bytes =
                        if is_csv { to_csv(&table, &zone) } else { to_xlsx(&table, &about, &zone) };
                    std::fs::write(&path, bytes).map(|()| path).map_err(|error| error.to_string())
                };
                let work = async { spawn_blocking(write).await.map_err(|error| error.to_string()) };
                app.run(work, |app, saved| {
                    app.toast(&match saved.flatten() {
                        Ok(path) => format!("Saved {}", path.display()),
                        Err(reason) => format!("The table wasn't saved: {reason}"),
                    });
                });
            });
        };
        let name = format!("Equipment {}.xlsx", now.strftime("%Y-%m-%d"));
        (self.around.ask_where)(NewFile::Equipment, name, Box::new(done));
    }
}
