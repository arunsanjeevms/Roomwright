//! Handing out files, finding files on the students' PCs, and collecting them.
//!
//! The core moves the files. This says what is going on, and asks before anything
//! is lost.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
};

use jiff::Timestamp;
use rw_console::{Collection, HandOut, Pickup, Sorting, Transfer, TransferState, measure};
use rw_proto::{
    PublicKey, Role, TransferId,
    files::{Afterwards, Folder, FoundFile, IfThere, Location, amount, first_of},
};
use slint::{ComponentHandle, SharedString};
use tokio::task::spawn_blocking;

use crate::{
    app::{App, list, on},
    found::{Deletion, FoundList},
    lesson::{NOBODY, put_first},
    transfers::{self, id_of, is_over},
    ui::{HandOutView, ItemRow, SearchView, SheetKind, TransferView},
};

/// In the order of the dialogs. The place after the last one stands for any other.
const FOLDERS: [Folder; 6] = [
    Folder::Desktop,
    Folder::Documents,
    Folder::Downloads,
    Folder::Pictures,
    Folder::Music,
    Folder::Videos,
];
/// Kilobytes per second, in the order of the dialog.
const SPEEDS: [Option<u32>; 7] =
    [None, Some(20 * 1024), Some(10 * 1024), Some(5 * 1024), Some(2 * 1024), Some(1024), Some(500)];
/// How many transfers the side panel shows.
const MOST_SHOWN: usize = 6;
/// Collected files never take the last of a drive's room, which Windows itself needs.
const SPARE_ROOM: u64 = 500 << 20;
const COLLECTED: &str = "Collected files";

/// Asks the person for files or folders. Calls back from any thread, with nothing if
/// they changed their mind.
pub type AskWhich = Box<dyn Fn(Wanted, Box<dyn FnOnce(Vec<PathBuf>) + Send>)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// Any number of files to hand out.
    Files,
    /// Any number of folders to hand out.
    Folders,
    /// One folder for collected files.
    Place,
    /// A text file with programs or websites.
    List,
    /// A table with names and groups.
    Names,
    /// A recording to watch, or one picture out of a folder of them.
    Recording,
    /// Where recordings go from now on.
    RecordingFolder,
    /// One folder for copies of recordings.
    Copies,
    /// The private key for an SFTP server.
    KeyFile,
}

/// Something that is about to be handed out.
struct Item {
    path: PathBuf,
    is_folder: bool,
    /// How many files it is and how much, or why it can't be read. It takes a moment.
    size: Option<Result<(usize, u64), String>>,
}

impl Item {
    fn name(&self) -> String {
        let name = self.path.file_name().unwrap_or(self.path.as_os_str());
        name.to_string_lossy().into_owned()
    }

    fn row(&self) -> ItemRow {
        let note = match &self.size {
            None => "Counting…".into(),
            Some(Err(reason)) => reason.clone(),
            Some(Ok((0, _))) => "Empty".into(),
            Some(Ok((_, bytes))) if !self.is_folder => amount(*bytes),
            Some(Ok((1, bytes))) => format!("1 file, {}", amount(*bytes)),
            Some(Ok((files, bytes))) => format!("{files} files, {}", amount(*bytes)),
        };
        ItemRow {
            name: self.name().into(),
            note: note.into(),
            is_folder: self.is_folder,
            warns: matches!(self.size, Some(Err(_))),
        }
    }
}

/// What the dialogs about files are busy with.
#[derive(Default)]
pub(crate) struct FileWork {
    items: RefCell<Vec<Item>>,
    found: RefCell<FoundList>,
    /// Where the files were found.
    searched: RefCell<Location>,
    /// The folder of the teacher that was picked last.
    picked: RefCell<Option<PathBuf>>,
    /// The transfer whose dialog is open.
    opened: Cell<Option<TransferId>>,
    /// Transfers that weren't over when someone last looked.
    going: RefCell<HashSet<TransferId>>,
}

impl App {
    pub(crate) fn connect_files(self: &Rc<Self>) {
        on!(self, on_add_items(folders) => |app| {
            let mailbox = app.mailbox.clone();
            let done = move |paths| mailbox.post(move |app| app.add_items(paths));
            let wanted = if folders { Wanted::Folders } else { Wanted::Files };
            (app.around.ask_which)(wanted, Box::new(done));
        });
        on!(self, on_take_item_out(index) => |app| {
            let index = index as usize;
            let mut items = app.files.items.borrow_mut();
            if index < items.len() {
                items.remove(index);
            }
            drop(items);
            app.show_items();
        });
        on!(self, on_hand_out(how) => |app| app.hand_out(&how));
        on!(self, on_look_for_files(how) => |app| app.look_for_files(&how));
        on!(self, on_choose_found(row) => |app| {
            app.files.found.borrow_mut().choose(row as usize);
            app.show_found_files();
        });
        on!(self, on_unfold_found(row) => |app| {
            app.files.found.borrow_mut().unfold(row as usize);
            app.show_found_files();
        });
        on!(self, on_collect_place_chosen(index) => |app| app.choose_place(index));
        on!(self, on_collect(sorting) => |app| app.collect_found(sorting));
        on!(self, on_delete_found() => |app| app.delete_found());
        on!(self, on_open_transfer(id) => |app| {
            let latest = || app.console.transfers().first().map(|transfer| transfer.id);
            if let Some(id) = id_of(&id).or_else(latest) {
                app.open_transfer(id);
            }
        });
        on!(self, on_stop_transfer(row) => |app| {
            app.change_transfer(row, |id, pcs| app.console.stop_transfer(id, pcs));
        });
        on!(self, on_retry_transfer(row) => |app| {
            app.change_transfer(row, |id, pcs| {
                app.files.going.borrow_mut().insert(id);
                app.console.retry_transfer(id, pcs);
            });
        });
        on!(self, on_speed_chosen(index) => |app| {
            let speed = SPEEDS.get(index as usize).copied().flatten();
            app.change_settings(|settings| settings.files.fastest = speed);
            app.console.set_speed_limit(app.console.settings().files.speed_limit());
        });
        on!(self, on_show_collected() => |app| app.show_collected());
    }

    /// Fills a dialog before it opens.
    pub(crate) fn files_sheet_opening(self: &Rc<Self>, kind: SheetKind) {
        let files = self.console.settings().files;
        let window = &self.window;
        if kind == SheetKind::HandOut {
            let (folder, below) = in_fields(&files.to);
            window.set_hand_out_as(HandOutView {
                folder,
                below,
                if_there: match files.if_there {
                    IfThere::KeepBoth => 0,
                    IfThere::Replace => 1,
                    IfThere::Leave => 2,
                },
                then: match files.then {
                    Afterwards::Nothing => 0,
                    Afterwards::OpenFile => 1,
                    Afterwards::ShowFolder => 2,
                },
            });
            self.files.items.borrow_mut().clear();
            self.show_items();
        } else {
            let (folder, below) = in_fields(&files.from);
            let names = files.sought.first().cloned().unwrap_or_default().into();
            window.set_search_for(SearchView { folder, below, names, deep: files.deep });
            self.show_sought(&files.sought);
            window.set_collect_sorting(i32::from(files.sorting == Sorting::Together));
            self.files.picked.replace(files.into.clone());
            self.show_places(files.into.is_some());
            self.files.found.borrow_mut().clear();
            self.show_found_files();
        }
    }

    // ---- Handing out

    /// Files are being dragged across the window, or no longer.
    pub fn hovering(&self, is_there: bool) {
        self.window.set_dropping(is_there);
    }

    /// Someone dropped files onto the window.
    pub fn dropped(self: &Rc<Self>, paths: Vec<PathBuf>) {
        self.hovering(false);
        match self.window.get_sheet() {
            SheetKind::HandOut => {}
            SheetKind::None if self.audience().is_empty() => return self.toast(NOBODY),
            SheetKind::None => self.window.invoke_open(SheetKind::HandOut),
            _ => return self.toast("Close the dialog first, then drop the files again"),
        }
        self.add_items(paths);
    }

    fn add_items(self: &Rc<Self>, paths: Vec<PathBuf>) {
        self.window.set_problem(SharedString::new());
        for path in paths {
            let is_new = self.files.items.borrow().iter().all(|item| item.path != path);
            if !is_new {
                continue;
            }
            let is_folder = path.is_dir();
            self.files.items.borrow_mut().push(Item { path: path.clone(), is_folder, size: None });
            let count = path.clone();
            let work = async move { spawn_blocking(move || measure(&count)).await };
            self.run(work, move |app, size| {
                let size = size.unwrap_or_else(|error| Err(error.to_string()));
                let mut items = app.files.items.borrow_mut();
                if let Some(item) = items.iter_mut().find(|item| item.path == path) {
                    item.size = Some(size);
                }
                drop(items);
                app.show_items();
            });
        }
        self.show_items();
    }

    fn show_items(&self) {
        let items = self.files.items.borrow();
        self.window.set_items(list(items.iter().map(Item::row).collect()));
        let sizes: Option<Vec<_>> = items.iter().map(|item| item.size.as_ref()).collect();
        let total = match sizes {
            Some(sizes) if sizes.len() > 1 => {
                let sizes = sizes.into_iter().filter_map(|size| size.as_ref().ok());
                let add = |sum: (usize, u64), size: &(usize, u64)| (sum.0 + size.0, sum.1 + size.1);
                let (files, bytes) = sizes.fold((0, 0), add);
                format!("{files} files, {}", amount(bytes))
            }
            _ => String::new(),
        };
        self.window.set_items_total(total.into());
    }

    fn hand_out(self: &Rc<Self>, how: &HandOutView) {
        let items: Vec<PathBuf> =
            self.files.items.borrow().iter().map(|item| item.path.clone()).collect();
        let audience = self.audience();
        let to = match location(how.folder, &how.below) {
            _ if items.is_empty() => Err("Choose a file or folder to hand out."),
            _ if audience.is_empty() => Err(NOBODY),
            to => to,
        };
        let to = match to {
            Ok(to) => to,
            Err(problem) => return self.window.set_problem(problem.into()),
        };
        let is_single = matches!(self.files.items.borrow().as_slice(), [only] if !only.is_folder);
        let if_there = match how.if_there {
            1 => IfThere::Replace,
            2 => IfThere::Leave,
            _ => IfThere::KeepBoth,
        };
        let then = match how.then {
            1 => Afterwards::OpenFile,
            2 => Afterwards::ShowFolder,
            _ => Afterwards::Nothing,
        };
        let now =
            if then == Afterwards::OpenFile && !is_single { Afterwards::ShowFolder } else { then };
        let wanted = HandOut { items, to: to.clone(), if_there, then: now };
        let id = self.console.hand_out(wanted, &audience);
        self.files.going.borrow_mut().insert(id);
        self.open_transfer(id);
        // Last, because it may have to say that something is wrong.
        self.change_settings(|settings| {
            let files = &mut settings.files;
            (files.to, files.if_there, files.then) = (to, if_there, then);
        });
    }

    // ---- Collecting

    fn look_for_files(self: &Rc<Self>, how: &SearchView) {
        self.window.set_problem(SharedString::new());
        let audience = self.audience();
        let at = match location(how.folder, &how.below) {
            _ if audience.is_empty() => Err(NOBODY),
            at => at,
        };
        let at = match at {
            Ok(at) => at,
            Err(problem) => return self.window.set_problem(problem.into()),
        };
        let names: Vec<String> = how.names.split(';').map(|name| name.trim().to_owned()).collect();
        let names: Vec<String> = names.into_iter().filter(|name| !name.is_empty()).collect();
        self.files.searched.replace(at.clone());
        let asked = {
            let room = self.room.borrow();
            audience.iter().map(|pc| (*pc, room.label(pc))).collect()
        };
        let search = self.files.found.borrow_mut().begin(asked);
        for pc in audience {
            let (console, mailbox) = (self.console.clone(), self.mailbox.clone());
            let (at, names, deep) = (at.clone(), names.clone(), how.deep);
            let work = async move {
                let found = |files: Vec<FoundFile>| {
                    mailbox.post(move |app| {
                        app.files.found.borrow_mut().found(search, &pc, files);
                        app.show_found_files();
                    });
                };
                console.find_files(&pc, at, names, deep, found).await
            };
            self.run(work, move |app, end| {
                let end = end.map_err(|error| error.to_string());
                app.files.found.borrow_mut().ended(search, &pc, end);
                app.show_found_files();
            });
        }
        self.show_found_files();
        // Last, because it may have to say that something is wrong.
        let sought = names.join("; ");
        self.change_settings(|settings| {
            let files = &mut settings.files;
            (files.from, files.deep) = (at, how.deep);
            if !sought.is_empty() {
                put_first(&mut files.sought, sought);
            }
        });
        self.show_sought(&self.console.settings().files.sought);
    }

    /// Offers the names that were looked for before.
    fn show_sought(&self, names: &[String]) {
        self.window.set_sought(list(names.iter().map(SharedString::from).collect()));
    }

    fn show_found_files(&self) {
        let found = self.files.found.borrow();
        let window = &self.window;
        window.set_found_files(list(found.rows(Timestamp::now(), &self.around.zone)));
        window.set_searching_files(found.is_searching());
        window.set_searched_files(found.has_begun());
        window.set_found_chosen(found.chosen().files as i32);
        let (note, warns) = found.note();
        window.set_found_note(note.into());
        window.set_found_warn(warns);
        // Only administrators may, and only where everyone's PC lets them.
        let may_delete = |pickup: &Pickup| self.console.role(&pickup.pc) == Some(Role::Admin);
        let pickups = found.pickups();
        window.set_may_delete(!pickups.is_empty() && pickups.iter().all(may_delete));
    }

    /// Offers a new folder in Documents, the one that was picked last, and any other.
    fn show_places(&self, is_picked: bool) {
        let picked = self.files.picked.borrow();
        let picked = picked.as_ref().map(|folder| folder.display().to_string());
        let is_picked = is_picked && picked.is_some();
        let places = std::iter::once("A new folder in Documents".to_owned())
            .chain(picked)
            .chain(["Another folder…".to_owned()]);
        self.window.set_collect_places(list(places.map(SharedString::from).collect()));
        self.window.set_collect_place(i32::from(is_picked));
    }

    fn choose_place(self: &Rc<Self>, index: i32) {
        let is_other = index > i32::from(self.files.picked.borrow().is_some());
        if !is_other {
            return;
        }
        let mailbox = self.mailbox.clone();
        let done = move |paths: Vec<PathBuf>| {
            mailbox.post(move |app| {
                let folder = paths.into_iter().next();
                let is_picked = folder.is_some();
                if is_picked {
                    app.files.picked.replace(folder);
                }
                app.show_places(is_picked);
            });
        };
        (self.around.ask_which)(Wanted::Place, Box::new(done));
    }

    fn collect_found(self: &Rc<Self>, sorting: i32) {
        self.window.set_problem(SharedString::new());
        let (pickups, bytes) = {
            let found = self.files.found.borrow();
            (found.pickups(), found.chosen().bytes)
        };
        if pickups.is_empty() {
            return;
        }
        let picked = match self.window.get_collect_place() {
            1 => self.files.picked.borrow().clone(),
            _ => None,
        };
        let into = picked.clone().unwrap_or_else(|| {
            let now = Timestamp::now().to_zoned_datetime(self.around.zone.clone());
            // Whoever finds the folder later should know that nobody wrote these.
            let of_whom = if self.around.open_practice.is_none() { "Practice class " } else { "" };
            let name = format!("{of_whom}{}", now.strftime("%Y-%m-%d %H.%M.%S"));
            self.around.documents.join(COLLECTED).join(name)
        });
        let sorting = if sorting == 1 { Sorting::Together } else { Sorting::Folders };
        let from = self.files.searched.borrow().clone();
        let place = into.clone();
        // A drive in the network may take a while to answer.
        let room = async move { spawn_blocking(move || room_in(&place)).await.ok().flatten() };
        self.run(room, move |app, room| {
            if let Some(room) = room
                && room.saturating_sub(SPARE_ROOM) < bytes
            {
                let problem = format!(
                    "These files are {}, and there is only room for {} in that place.",
                    amount(bytes),
                    amount(room.saturating_sub(SPARE_ROOM)),
                );
                return app.window.set_problem(problem.into());
            }
            let id = app.console.collect(Collection { from, pickups, into, sorting });
            app.files.going.borrow_mut().insert(id);
            app.open_transfer(id);
            app.change_settings(|settings| {
                (settings.files.into, settings.files.sorting) = (picked, sorting);
            });
        });
    }

    fn delete_found(self: &Rc<Self>) {
        let pickups = self.files.found.borrow().pickups();
        let from = self.files.searched.borrow().clone();
        self.files.found.borrow_mut().say("Moving them to the Recycle Bin…".into());
        self.show_found_files();
        let console = self.console.clone();
        let work = async move {
            let deletions = pickups.into_iter().map(|Pickup { pc, user, files, .. }| {
                let (console, from) = (console.clone(), from.clone());
                let files: Vec<String> = files.into_iter().map(|file| file.path).collect();
                tokio::spawn(async move {
                    let result = console.delete_files(&pc, &user, from, &files).await;
                    Deletion { pc, files, result: result.map_err(|error| error.to_string()) }
                })
            });
            let mut done = Vec::new();
            // They all start at once and are only waited for in turn.
            for deletion in deletions.collect::<Vec<_>>() {
                done.extend(deletion.await);
            }
            done
        };
        self.run(work, |app, deletions| {
            app.files.found.borrow_mut().deleted(deletions);
            app.show_found_files();
        });
    }

    // ---- On their way

    /// Opens the dialog about a transfer.
    fn open_transfer(&self, id: TransferId) {
        self.files.opened.set(Some(id));
        let speed = self.console.settings().files.fastest;
        let speed = SPEEDS.iter().position(|limit| *limit == speed);
        self.window.set_transfer_speed(speed.map_or(0, |index| index as i32));
        self.show_transfers();
        self.window.set_problem(SharedString::new());
        self.window.set_sheet(SheetKind::Transfer);
    }

    fn opened_transfer(&self, transfers: &[Transfer]) -> Option<usize> {
        let opened = self.files.opened.get()?;
        transfers.iter().position(|transfer| transfer.id == opened)
    }

    pub(crate) fn transfers_changed(&self) {
        let transfers = self.show_transfers();
        let is_open = self.window.get_sheet() == SheetKind::Transfer;
        for transfer in &transfers {
            let mut going = self.files.going.borrow_mut();
            if !is_over(transfer) {
                going.insert(transfer.id);
            } else if going.remove(&transfer.id)
                && !(is_open && self.files.opened.get() == Some(transfer.id))
            {
                let room = self.room.borrow();
                let outcome = transfers::outcome(transfer, &|pc| room.label(pc));
                if !outcome.is_empty() {
                    self.toast(&outcome);
                }
            }
        }
    }

    /// Shows how far everything is, wherever that can be seen.
    fn show_transfers(&self) -> Vec<Transfer> {
        let transfers = self.console.transfers();
        let mut moving: HashMap<PublicKey, f32> = HashMap::new();
        for progress in transfers.iter().flat_map(|transfer| &transfer.pcs) {
            if progress.state == TransferState::Running {
                moving.entry(progress.pc).or_insert_with(|| transfers::share(progress));
            }
        }
        if self.room.borrow_mut().set_moving(moving) {
            self.redraw();
        }

        let room = self.room.borrow();
        let names = |pc: &PublicKey| room.label(pc);
        let window = &self.window;
        let shown = transfers.iter().take(MOST_SHOWN);
        let view = |transfer| transfers::view(transfer, &names, &self.around.documents);
        window.set_transfers(list(shown.map(view).collect()));
        let mut going = transfers.iter().filter(|transfer| !is_over(transfer));
        let latest = going.next().map(view);
        window.set_moving(latest.unwrap_or_default());
        window.set_moving_others(going.count() as i32);
        if let Some(opened) = self.opened_transfer(&transfers) {
            window.set_transfer(view(&transfers[opened]));
            window.set_transfer_pcs(list(transfers::rows(&transfers[opened], &names)));
        }
        drop(room);
        transfers
    }

    /// Does something for one PC of the transfer that is open, or for all with -1.
    fn change_transfer(&self, row: i32, change: impl FnOnce(TransferId, &[PublicKey])) {
        let transfers = self.console.transfers();
        let Some(opened) = self.opened_transfer(&transfers) else { return };
        let pcs: Vec<PublicKey> =
            transfers[opened].pcs.iter().map(|progress| progress.pc).collect();
        let pcs = match usize::try_from(row) {
            Ok(row) => pcs.get(row..=row).unwrap_or_default(),
            Err(_) => &pcs,
        };
        change(transfers[opened].id, pcs);
    }

    fn show_collected(self: &Rc<Self>) {
        let transfers = self.console.transfers();
        let opened = self.opened_transfer(&transfers);
        let Some(folder) = opened.and_then(|opened| transfers[opened].folder.clone()) else {
            return;
        };
        if let Err(reason) = (self.around.show_folder)(&folder) {
            self.toast(&format!("The folder could not be opened: {reason}"));
        }
    }

    /// Whether the window may close now. If files are still on their way, it asks.
    pub fn may_close(&self) -> bool {
        let transfers = self.console.transfers();
        let going: Vec<&Transfer> =
            transfers.iter().filter(|transfer| !is_over(transfer)).collect();
        let what = if let Some(latest) = going.first() {
            let room = self.room.borrow();
            let TransferView { heading, note, .. } =
                transfers::view(latest, &|pc| room.label(pc), &self.around.documents);
            format!("{}. {note}.", first_of(&heading, going.len()))
        } else if let Some(copies) = self.unfinished_copies() {
            copies.to_owned()
        } else {
            return true;
        };
        self.window.set_still_going(what.into());
        // Someone may have closed it from the taskbar.
        self.window.window().set_minimized(false);
        self.window.set_sheet(SheetKind::StillGoing);
        false
    }
}

/// The folder that is meant by what someone chose and typed.
fn location(folder: i32, below: &str) -> Result<Location, &'static str> {
    let below = below.trim();
    let known = usize::try_from(folder).ok().and_then(|index| FOLDERS.get(index));
    let Some(folder) = known.cloned() else {
        let is_whole = below.starts_with("\\\\")
            || below.starts_with('%')
            || below.get(1..3).is_some_and(|start| [":\\", ":/"].contains(&start));
        let at = Location { folder: Folder::Other(below.into()), below: String::new() };
        return if is_whole && at.is_valid() {
            Ok(at)
        } else {
            Err("Type the full path of the folder, such as D:\\Lessons.")
        };
    };
    // As people type it, with slashes of either kind and perhaps too many.
    let parts = below.split(['\\', '/']).map(str::trim).filter(|part| !part.is_empty());
    let at = Location { folder, below: parts.collect::<Vec<_>>().join("\\") };
    if at.is_valid() {
        Ok(at)
    } else {
        Err("Windows can't have a folder with this name. Leave out < > : \" | ? * and dots at the \
             end.")
    }
}

/// The other way round.
fn in_fields(location: &Location) -> (i32, SharedString) {
    match FOLDERS.iter().position(|folder| *folder == location.folder) {
        Some(index) => (index as i32, location.below.as_str().into()),
        None => {
            let path = match &location.folder {
                Folder::Other(path) => path.as_str(),
                _ => "",
            };
            (FOLDERS.len() as i32, path.into())
        }
    }
}

/// How much fits into a folder that may not exist yet.
fn room_in(folder: &Path) -> Option<u64> {
    let there = folder.ancestors().find(|folder| folder.is_dir())?;
    rw_win::files::room(there).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_can_be_typed_the_way_people_do() {
        let below = |typed: &str| location(1, typed).map(|at| at.to_string());
        assert_eq!(below(" "), Ok("Documents".into()));
        assert_eq!(below(" Homework/Week 3\\ "), Ok(r"Documents\Homework\Week 3".into()));
        assert_eq!(below(r"\Homework\\ Week 3 "), Ok(r"Documents\Homework\Week 3".into()));
        assert!(below("Homework?").unwrap_err().contains("Leave out"));
        assert!(below(r"..\..\Windows").is_err());

        let other = |typed: &str| location(6, typed).map(|at| at.folder);
        for path in [r"D:\Lessons", "D:/Lessons", r"\\server\homes", r"%PUBLIC%\Lessons"] {
            assert_eq!(other(path), Ok(Folder::Other(path.into())));
        }
        for path in ["", "Lessons", "D:", r"\Lessons", "Größe"] {
            assert!(other(path).unwrap_err().contains("full path"), "{path}");
        }
    }

    #[test]
    fn what_was_used_last_is_offered_again() {
        for typed in [(0, ""), (1, r"Homework\Week 3"), (5, "Films"), (6, r"D:\Lessons")] {
            let (folder, below) = in_fields(&location(typed.0, typed.1).unwrap());
            assert_eq!((folder, below.as_str()), typed);
        }
    }

    #[test]
    fn room_is_known_before_a_folder_exists() {
        let folder = tempfile::tempdir().unwrap();
        assert!(room_in(&folder.path().join("Collected").join("Today")).unwrap() > 0);
        assert_eq!(room_in(Path::new(r"no\such\folder")), None);
    }
}
