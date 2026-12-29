//! The programs on a made-up PC: which ones are open, and what a teacher can do
//! with them from the console.

use std::{
    cell::{Cell, RefCell},
    path::Path,
    sync::Arc,
};

use jiff::Timestamp;
use rw_proto::{Launch, Reply, RunningProgram};
use rw_student::{InFront, OpenPage, OpenProgram, ProcessCost};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};

use super::{
    files::{FileWindow, OwnFiles},
    screens::{Facts, lock},
};
use crate::ui::{PracticeScreen, Program, Unsaved};

/// In the order of the buttons along the bottom of the screen.
const ALL: [Program; 8] = [
    Program::Writer,
    Program::Browser,
    Program::Tables,
    Program::Graphs,
    Program::Draw,
    Program::Code,
    Program::Game,
    Program::Files,
];

/// Where the pages in the browser are, and what they are called. The windows know
/// them in the same order.
pub const PAGES: [(&str, &str); 3] = [
    ("atlas.example/rivers", "Rivers of Europe"),
    ("sky.example/clouds", "Clouds explained"),
    ("power.example/dam", "A dam from the inside"),
];

const MB: u64 = 1024;
/// Works in the background, without a window.
pub const BACKUP: (&str, &str) = ("Cloud Backup", "cloudbackup.exe");
const BACKUP_MEMORY: u64 = 38 * MB;
/// What no teacher may close.
pub const ESSENTIAL: [(&str, &str, u64); 2] =
    [("Desktop", "desktop.exe", 72 * MB), ("Roomwright", "roomwright-agent.exe", 31 * MB)];

pub struct Facet {
    pub name: &'static str,
    pub file: &'static str,
    /// In KB.
    pub memory: u64,
}

/// How much of one processor core a program keeps busy.
pub fn effort(file: &str) -> f64 {
    match file {
        "starhopper.exe" => 0.62,
        "browser.exe" => 0.14,
        "code.exe" => 0.08,
        "cloudbackup.exe" => 0.05,
        "draw.exe" | "graphs.exe" => 0.04,
        _ => 0.015,
    }
}

pub fn facet(program: Program) -> Option<Facet> {
    let (name, file, memory) = match program {
        Program::Desktop => return None,
        Program::Writer => ("Writer", "writer.exe", 96),
        Program::Browser => ("Browser", "browser.exe", 412),
        Program::Tables => ("Tables", "tables.exe", 88),
        Program::Graphs => ("Graphs", "graphs.exe", 54),
        Program::Draw => ("Draw", "draw.exe", 71),
        Program::Code => ("Code", "code.exe", 130),
        Program::Game => ("Star Hopper", "starhopper.exe", 640),
        Program::Files => ("Files", "files.exe", 47),
    };
    Some(Facet { name, file, memory: memory * MB })
}

pub fn name_of(program: Program) -> Option<&'static str> {
    facet(program).map(|facet| facet.name)
}

pub fn named(name: &str) -> Option<Program> {
    ALL.into_iter().find(|program| name_of(*program) == Some(name))
}

/// An open program. Each time it is started, it gets another number.
#[derive(Clone, Copy)]
struct Open {
    program: Program,
    process: u32,
    started: Timestamp,
}

pub struct Programs {
    screen: Weak<PracticeScreen>,
    facts: Arc<Facts>,
    pub files: FileWindow,
    /// Those that are open, with the one that was used last at the end.
    open: RefCell<Vec<Open>>,
    last_process: Cell<u32>,
    has_backup: Cell<bool>,
    /// When everything without a window was started.
    began: Timestamp,
    /// Someone closed the student's work without saving it.
    lost: Cell<bool>,
}

impl Programs {
    /// Doesn't keep the screen, which has to be able to keep this.
    pub fn new(screen: &PracticeScreen, facts: Arc<Facts>, files: Arc<OwnFiles>) -> Self {
        Self {
            screen: screen.as_weak(),
            facts,
            files: FileWindow::new(screen, files),
            open: RefCell::default(),
            last_process: Cell::new(100),
            has_backup: Cell::new(true),
            began: Timestamp::now(),
            lost: Cell::default(),
        }
    }

    pub fn is_open(&self, program: Program) -> bool {
        self.open.borrow().iter().any(|open| open.program == program)
    }

    fn start(&self, program: Program) -> Open {
        self.last_process.update(|last| last + 1);
        Open { program, process: self.last_process.get(), started: Timestamp::now() }
    }

    /// Whether work has been lost since the last time someone asked.
    pub fn has_lost_work(&self) -> bool {
        self.lost.take()
    }

    /// Opens a program or brings it to the front. The desktop comes to the front
    /// without closing anything.
    pub fn show(&self, program: Program) {
        if program == Program::Files && !self.is_open(program) {
            self.files.open();
        }
        self.bring(program);
    }

    /// Shows a file or folder in front.
    pub fn look_at(&self, what: &Path) {
        self.files.look_at(what);
        self.bring(Program::Files);
    }

    fn bring(&self, program: Program) {
        if program != Program::Desktop {
            let mut open = self.open.borrow_mut();
            let before = open.iter().position(|open| open.program == program);
            let one = before.map_or_else(|| self.start(program), |at| open.remove(at));
            open.push(one);
        }
        self.put_in_front(program);
    }

    /// Opens it behind the others.
    pub fn show_behind(&self, program: Program) {
        if !self.is_open(program) {
            self.open.borrow_mut().insert(0, self.start(program));
            self.mark_open();
        }
    }

    fn put_in_front(&self, program: Program) {
        let Some(screen) = self.screen.upgrade() else { return };
        if screen.get_program() != program {
            screen.set_asks_to_save(false);
        }
        screen.set_program(program);
        screen.set_typed(screen.get_typed() + 1);
        self.mark_open();
        lock(&self.facts.status).active_app = name_of(program).map(str::to_owned);
    }

    fn mark_open(&self) {
        if let Some(screen) = self.screen.upgrade() {
            let marks: Vec<bool> = ALL.iter().map(|program| self.is_open(*program)).collect();
            screen.set_running(ModelRc::new(VecModel::from(marks)));
        }
    }

    /// What the cross in the corner does. Writer asks whether to save first.
    pub fn leave(&self, program: Program) {
        if program == Program::Writer {
            self.show(program);
            if let Some(screen) = self.screen.upgrade() {
                screen.set_asks_to_save(true);
            }
        } else {
            self.end(program);
        }
    }

    /// The answer to Writer's question.
    pub fn decide(&self, what: Unsaved) {
        if let Some(screen) = self.screen.upgrade() {
            screen.set_asks_to_save(false);
        }
        match what {
            Unsaved::Save => self.end(Program::Writer),
            Unsaved::Discard => {
                self.lost.set(true);
                self.end(Program::Writer);
            }
            Unsaved::KeepOpen => {}
        }
    }

    fn end(&self, program: Program) {
        let next = {
            let mut open = self.open.borrow_mut();
            open.retain(|other| other.program != program);
            open.last().map_or(Program::Desktop, |open| open.program)
        };
        let is_in_front = self.screen.upgrade().is_some_and(|s| s.get_program() == program);
        if is_in_front {
            self.put_in_front(next);
        } else {
            self.mark_open();
        }
    }

    /// When the student signs out.
    pub fn end_all(&self) {
        self.open.borrow_mut().clear();
        self.has_backup.set(true);
        self.put_in_front(Program::Desktop);
        lock(&self.facts.status).active_app = None;
    }

    pub fn list(&self) -> Vec<RunningProgram> {
        let running = |name: &str, file: &str, windows, memory_kb, essential| RunningProgram {
            name: name.into(),
            file: file.into(),
            windows,
            memory_kb,
            essential,
        };
        let open = self.open.borrow();
        let mut programs: Vec<RunningProgram> = open
            .iter()
            .filter_map(|open| Some((open.program, facet(open.program)?)))
            .map(|(program, facet)| {
                let title = vec![self.title(program)];
                running(facet.name, facet.file, title, facet.memory, false)
            })
            .collect();
        if self.has_backup.get() {
            programs.push(running(BACKUP.0, BACKUP.1, vec![], BACKUP_MEMORY, false));
        }
        let essential = ESSENTIAL.iter();
        programs.extend(essential.map(|(name, file, kb)| running(name, file, vec![], *kb, true)));
        programs
    }

    fn title(&self, program: Program) -> String {
        let Some(screen) = self.screen.upgrade() else { return String::new() };
        match program {
            Program::Desktop => String::new(),
            Program::Writer => format!("{} – Writer", screen.get_essay_title()),
            Program::Browser => {
                let visited = screen.get_visited();
                let page = screen.get_page() as usize % PAGES.len();
                let title = if visited.is_empty() { PAGES[page].1 } else { visited.as_str() };
                format!("{title} – Browser")
            }
            Program::Tables => "Rainfall – Tables".into(),
            Program::Graphs => "Graph of the day – Graphs".into(),
            Program::Draw => "Landscape – Draw".into(),
            Program::Code => "rain_gauge.py – Code".into(),
            Program::Game => "Star Hopper".into(),
            Program::Files => format!("{} – Files", screen.get_file_name()),
        }
    }

    // ---- What the rules look at and close

    pub fn in_use(&self) -> Vec<OpenProgram> {
        let describe = |open: &Open| {
            let Facet { name, file, .. } = facet(open.program)?;
            let path = match open.program {
                // Windows itself shows the folders on a real PC.
                Program::Files => r"C:\Windows\explorer.exe".into(),
                _ => format!(r"C:\Program Files\{name}\{file}"),
            };
            Some(OpenProgram {
                process: open.process,
                started: open.started,
                name: name.into(),
                file: file.into(),
                path: Some(path),
                product: None,
            })
        };
        self.open.borrow().iter().filter_map(describe).collect()
    }

    /// What the student is using right now.
    pub fn in_front(&self) -> Option<InFront> {
        let program = self.screen.upgrade()?.get_program();
        let open = self.open.borrow();
        let window = open.iter().find(|open| open.program == program)?.process.into();
        let Facet { name, file, .. } = facet(program)?;
        Some(InFront { window, name: name.into(), file: file.into() })
    }

    /// How long everything here would have kept the processor busy on a real PC.
    pub fn costs(&self) -> Vec<ProcessCost> {
        let now = Timestamp::now();
        let cost = |process, started: Timestamp, name: &str, file: &str, memory_kb| {
            let ran = now.duration_since(started).unsigned_abs();
            ProcessCost {
                process,
                started,
                name: name.into(),
                file: file.into(),
                processor: ran.mul_f64(effort(file)),
                memory: memory_kb * 1024,
            }
        };
        let open = self.open.borrow();
        let windows = open.iter().filter_map(|Open { program, process, started }| {
            let Facet { name, file, memory } = facet(*program)?;
            Some(cost(*process, *started, name, file, memory))
        });
        let mut costs: Vec<ProcessCost> = windows.collect();
        if self.has_backup.get() {
            costs.push(cost(90, self.began, BACKUP.0, BACKUP.1, BACKUP_MEMORY));
        }
        let essential = (1..).zip(ESSENTIAL);
        costs.extend(essential.map(|(at, (name, file, kb))| cost(at, self.began, name, file, kb)));
        costs
    }

    /// Closes one program, and says which one that was.
    pub fn end_copy(&self, process: u32, force: bool) -> Option<Program> {
        let is_it = |open: &&Open| open.process == process;
        let program = self.open.borrow().iter().find(is_it).map(|open| open.program)?;
        if force {
            self.lost.set(matches!(program, Program::Writer | Program::Code));
            self.end(program);
        } else {
            self.leave(program);
        }
        Some(program)
    }

    /// The page in the browser, which never has more than one tab.
    pub fn page(&self) -> Option<OpenPage> {
        let is_browser = |open: &&Open| open.program == Program::Browser;
        let window = self.open.borrow().iter().find(is_browser)?.process.into();
        let screen = self.screen.upgrade()?;
        let visited = screen.get_visited();
        let (address, title) = match visited.as_str() {
            "" => PAGES[screen.get_page() as usize % PAGES.len()],
            visited => (visited, visited),
        };
        Some(OpenPage { window, address: Some(address.into()), title: title.into() })
    }

    /// Goes from this page to another, or closes the browser. False if somebody has
    /// left the page already.
    pub fn leave_page(&self, page: &OpenPage, instead: Option<&str>) -> bool {
        if self.page().as_ref() != Some(page) {
            return false;
        }
        match instead {
            Some(address) => self.visit(without_scheme(address).unwrap_or(address)),
            None => self.end(Program::Browser),
        }
        true
    }

    // ---- What a teacher asks for from the console

    /// Closes a program by its file, in the words of a real PC if it can't.
    pub fn close(&self, file: &str, force: bool) -> Result<Reply, String> {
        let is_it = |running: &RunningProgram| running.file.eq_ignore_ascii_case(file);
        let Some(running) = self.list().into_iter().find(is_it) else {
            return Err(format!("{file} isn't running here"));
        };
        let RunningProgram { name, windows, essential, .. } = running;
        if essential {
            return Err(format!("{name} belongs to Windows or to Roomwright and can't be closed"));
        }
        if windows.is_empty() && !force {
            return Err(format!("{name} has no window. It can only be closed by force"));
        }
        let left = match named(&name) {
            None => {
                self.has_backup.set(false);
                0
            }
            Some(program) if force => {
                self.lost.set(matches!(program, Program::Writer | Program::Code));
                self.end(program);
                0
            }
            Some(program) => {
                self.leave(program);
                u32::from(self.is_open(program))
            }
        };
        Ok(Reply::Closed { name, left })
    }

    /// Opens a website or one of the programs that are there.
    pub fn launch(&self, launch: &Launch) -> Result<(), String> {
        let what = launch.what.trim();
        if let Some(address) = without_scheme(what) {
            self.visit(address);
            self.show(Program::Browser);
            return Ok(());
        }
        let is_it = |program: &Program| {
            facet(*program).is_some_and(|Facet { name, file, .. }| {
                let stem = file.trim_end_matches(".exe");
                [name, file, stem].iter().any(|known| known.eq_ignore_ascii_case(what))
            })
        };
        match ALL.into_iter().find(is_it) {
            Some(program) => {
                self.show(program);
                Ok(())
            }
            None => Err(format!(
                "{what} can't be found here. A made-up PC has websites, Writer, Browser, Tables, \
                 Graphs, Draw, Code, Star Hopper and Files"
            )),
        }
    }

    /// Goes to an address in the browser.
    pub fn visit(&self, address: &str) {
        let Some(screen) = self.screen.upgrade() else { return };
        let address = address.trim();
        screen.set_scroll(0.0);
        match PAGES.iter().position(|(own, _)| *own == address) {
            Some(page) => {
                screen.set_page(page as i32);
                screen.set_visited(SharedString::new());
            }
            None => screen.set_visited(address.into()),
        }
    }
}

/// An address the way browsers show it. `None` if it isn't one.
fn without_scheme(address: &str) -> Option<&str> {
    let rest = address.strip_prefix("https://").or_else(|| address.strip_prefix("http://"));
    rest.map(|rest| rest.trim_end_matches('/'))
}

#[cfg(test)]
mod tests {
    use rw_proto::RunCommand;
    use rw_student::{InUse, Platform};

    use super::{
        super::{
            pc::PracticePc,
            screens::{
                Screens,
                tests::{eventually, working},
            },
        },
        *,
    };

    /// One student, and the PC as a console sees it.
    fn student(program: Program, haste: u32) -> (Screens, PracticePc) {
        let screens = Screens::start(vec![working(program)], haste).unwrap();
        let (pc, _) = PracticePc::new(&screens, 0);
        (screens, pc)
    }

    fn running(pc: &PracticePc) -> Vec<RunningProgram> {
        match pc.run(&RunCommand::Programs) {
            Ok(Reply::Programs(programs)) => programs,
            other => panic!("{other:?}"),
        }
    }

    fn files(pc: &PracticePc) -> Vec<String> {
        running(pc).into_iter().map(|program| program.file).collect()
    }

    fn close(pc: &PracticePc, file: &str, force: bool) -> Result<(String, u32), String> {
        match pc.run(&RunCommand::Close { file: file.into(), force })? {
            Reply::Closed { name, left } => Ok((name, left)),
            other => panic!("{other:?}"),
        }
    }

    fn in_front(pc: &PracticePc) -> Option<String> {
        pc.status().active_app
    }

    #[test]
    fn a_program_closes_and_an_essay_is_saved_first() {
        let (_screens, pc) = student(Program::Game, 10);
        let background = ["cloudbackup.exe", "desktop.exe", "roomwright-agent.exe"];
        assert_eq!(files(&pc)[..2], ["writer.exe", "starhopper.exe"]);
        assert_eq!(files(&pc)[2..], background);
        assert_eq!(close(&pc, "StarHopper.exe", false), Ok(("Star Hopper".into(), 0)));
        assert_eq!(in_front(&pc).as_deref(), Some("Writer"));

        assert_eq!(close(&pc, "writer.exe", false), Ok(("Writer".into(), 1)));
        eventually("the student has saved", || files(&pc) == background);
        assert_eq!(in_front(&pc), None);
    }

    #[test]
    fn nothing_is_asked_when_a_program_is_closed_by_force() {
        let (_screens, pc) = student(Program::Writer, 1);
        assert_eq!(close(&pc, "writer.exe", true), Ok(("Writer".into(), 0)));
        // The first student always has a browser open behind the essay.
        assert_eq!(in_front(&pc).as_deref(), Some("Browser"));
    }

    #[test]
    fn what_cant_be_closed_is_explained() {
        let (_screens, pc) = student(Program::Draw, 1);
        let refused = |file, force| close(&pc, file, force).unwrap_err();
        assert!(refused("writer.exe", false).contains("isn't running"));
        assert!(refused("desktop.exe", true).contains("can't be closed"));
        assert!(refused("cloudbackup.exe", false).contains("only be closed by force"));
        assert_eq!(close(&pc, "cloudbackup.exe", true), Ok(("Cloud Backup".into(), 0)));
        assert!(!files(&pc).contains(&"cloudbackup.exe".into()));
    }

    #[test]
    fn rules_find_programs_and_pages_to_close() {
        let (_screens, pc) = student(Program::Browser, 1);
        let open = InUse::programs(&pc);
        let [browser] = &open[..] else { panic!("{open:?}") };
        assert_eq!((browser.name.as_str(), browser.file.as_str()), ("Browser", "browser.exe"));
        let page = pc.pages().remove(0);
        assert_eq!(page.address.as_deref(), Some(PAGES[0].0));

        pc.leave(&page, Some("https://school.example/rules/")).unwrap();
        let instead = pc.pages().remove(0);
        assert_eq!(instead.address.as_deref(), Some("school.example/rules"));
        // Somebody was faster.
        pc.leave(&page, None).unwrap();
        assert_eq!(pc.pages().len(), 1);
        pc.leave(&instead, None).unwrap();
        assert!(pc.pages().is_empty() && !files(&pc).contains(&"browser.exe".into()));

        // Opened again, it is another copy.
        let launch = Launch { what: "browser".into(), arguments: String::new() };
        pc.run(&RunCommand::Open(launch)).unwrap();
        let again = InUse::programs(&pc);
        let again = again.iter().find(|program| program.file == "browser.exe").unwrap();
        assert_ne!(again.process, browser.process);
        pc.end(browser.process, true).unwrap();
        assert!(files(&pc).contains(&"browser.exe".into()));
        pc.end(again.process, true).unwrap();
        assert!(!files(&pc).contains(&"browser.exe".into()));
    }

    #[test]
    fn websites_and_programs_open_in_front() {
        let (_screens, pc) = student(Program::Code, 1);
        let open = |what: &str| {
            pc.run(&RunCommand::Open(Launch { what: what.into(), arguments: String::new() }))
        };
        let title = |file: &str| {
            let program = running(&pc).into_iter().find(|program| program.file == file).unwrap();
            program.windows.concat()
        };
        open("https://sky.example/clouds").unwrap();
        assert_eq!(in_front(&pc).as_deref(), Some("Browser"));
        assert_eq!(title("browser.exe"), "Clouds explained – Browser");
        open("http://example.org/plan/").unwrap();
        assert_eq!(title("browser.exe"), "example.org/plan – Browser");
        for (what, name) in
            [("tables", "Tables"), ("Star Hopper", "Star Hopper"), ("DRAW.EXE", "Draw")]
        {
            open(what).unwrap();
            assert_eq!(in_front(&pc).as_deref(), Some(name));
        }
        assert!(open(r"C:\Lessons\rivers.pdf").unwrap_err().contains("can't be found here"));
        pc.run(&RunCommand::ShowDesktop).unwrap();
        assert_eq!(in_front(&pc), None);
        assert!(files(&pc).contains(&"draw.exe".into()), "everything is still open");
    }
}
