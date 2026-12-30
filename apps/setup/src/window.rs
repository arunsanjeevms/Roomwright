//! The installer's window: which PC this is, what is needed for that, and how it went.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use jiff::tz::TimeZone;
use rw_link::EnrolmentFile;
use rw_proto::Role;
use slint::{ComponentHandle, PlatformError, SharedString, Weak};

use crate::{
    VERSION,
    student::{enrolment_in, read_enrolment},
};

slint::include_modules!();

/// Something to do on the thread of the window.
pub type Task = Box<dyn FnOnce(&SetupWindow) + Send>;
/// Sees to it that a task gets there.
pub type Later = Arc<dyn Fn(&Weak<SetupWindow>, Task) + Send + Sync>;
/// Does something that takes a while, on another thread.
pub type Work = fn(Box<dyn FnOnce() + Send>);
pub type Chosen = Box<dyn FnOnce(Option<PathBuf>) + Send>;

/// One of the two halves, as it is on this PC.
#[derive(Clone, Debug, Default)]
pub struct Half {
    pub installed: Option<String>,
    pub megabytes: usize,
}

/// What the window can do to this PC. Tests and pictures have a made-up one.
pub trait Pc: Send + Sync + 'static {
    fn teacher(&self) -> Half;
    fn student(&self) -> Half;
    /// Where the console goes.
    fn teacher_folder(&self) -> PathBuf;
    /// What the teacher's console calls this PC, such as "LAB-07, 10.0.4.17".
    fn name(&self) -> String;
    fn is_administrator(&self) -> bool;
    /// The folder with the installer.
    fn beside_installer(&self) -> Option<PathBuf>;
    fn install_teacher(&self, on_desktop: bool) -> Result<(), String>;
    /// Returns warnings.
    fn install_student(&self, enrolment: Option<&Path>) -> Result<String, String>;
    /// Starts the installer once more with more rights. It then goes on by itself.
    /// Fails if nobody agreed to that.
    fn ask_administrator(&self, enrolment: Option<&Path>) -> Result<(), String>;
    /// Asks for an enrolment file, and calls back from any thread.
    fn choose_file(&self, chosen: Chosen);
    fn open_console(&self, practice: bool);
}

/// How the window starts, and how it gets back to its own thread.
pub struct Opening {
    pub for_student: bool,
    pub enrolment: Option<PathBuf>,
    /// Begins without waiting for a click, because somebody has clicked already.
    pub right_away: bool,
    pub work: Work,
    pub later: Later,
    pub leave: Rc<dyn Fn()>,
}

/// Makes the window. Whoever calls this shows it.
pub fn make(pc: Arc<dyn Pc>, opening: Opening) -> Result<SetupWindow, PlatformError> {
    let window = SetupWindow::new()?;
    window.set_version(VERSION.into());
    let (teacher, student) = (pc.teacher(), pc.student());
    // Whoever has one half already usually wants the newer one of that.
    let page = match () {
        () if opening.for_student
            || (student.installed.is_some() && teacher.installed.is_none()) =>
        {
            Page::Student
        }
        () if teacher.installed.is_some() => Page::Teacher,
        () => Page::Choose,
    };
    window.set_teacher_installed(teacher.installed.unwrap_or_default().into());
    window.set_student_installed(student.installed.unwrap_or_default().into());
    window.set_teacher_megabytes(teacher.megabytes as i32);
    window.set_student_megabytes(student.megabytes as i32);
    window.set_teacher_folder(pc.teacher_folder().display().to_string().into());
    window.set_this_pc(pc.name().into());
    window.set_is_administrator(pc.is_administrator());
    window.set_for_student(page == Page::Student);
    window.set_page(page);

    let weak = window.as_weak();
    let own = Arc::clone(&pc);
    window.on_look_for_file(move || {
        let Some(window) = weak.upgrade().filter(|window| window.get_file().is_empty()) else {
            return;
        };
        if let Some(file) = own.beside_installer().and_then(|folder| enrolment_in(&folder)) {
            show_file(&window, &file);
        }
    });
    let (own, later, weak) = (Arc::clone(&pc), Arc::clone(&opening.later), window.as_weak());
    window.on_choose_file(move || {
        let (later, weak) = (Arc::clone(&later), weak.clone());
        own.choose_file(Box::new(move |file| {
            if let Some(file) = file {
                later(&weak, Box::new(move |window| show_file(window, &file)));
            }
        }));
    });
    let (own, later, weak) = (Arc::clone(&pc), Arc::clone(&opening.later), window.as_weak());
    let work = opening.work;
    window.on_install(move || {
        if let Some(window) = weak.upgrade() {
            install(&window, &own, &later, work);
        }
    });
    let (own, leave) = (Arc::clone(&pc), Rc::clone(&opening.leave));
    window.on_open(move |practice| {
        own.open_console(practice);
        leave();
    });
    window.on_leave(move || (opening.leave)());

    match &opening.enrolment {
        Some(file) => show_file(&window, file),
        None if page == Page::Student => window.invoke_look_for_file(),
        None => {}
    }
    // Without an administrator it would start itself over and over.
    if opening.right_away && pc.is_administrator() && window.get_problem().is_empty() {
        window.invoke_install();
    }
    Ok(window)
}

fn install(window: &SetupWindow, pc: &Arc<dyn Pc>, later: &Later, work: Work) {
    let (pc, later, weak) = (Arc::clone(pc), Arc::clone(later), window.as_weak());
    let for_student = window.get_for_student();
    let on_desktop = window.get_on_desktop();
    let file = Some(window.get_file()).filter(|file| !file.is_empty());
    let file = file.map(|file| PathBuf::from(file.as_str()));
    window.set_problem(SharedString::new());
    window.set_page(Page::Working);
    work(Box::new(move || {
        if for_student && !pc.is_administrator() {
            let asked = pc.ask_administrator(file.as_deref());
            later(
                &weak,
                Box::new(move |window| match asked {
                    // The other one goes on, in a window of its own.
                    Ok(()) => window.invoke_leave(),
                    Err(problem) => fail(window, &problem),
                }),
            );
            return;
        }
        let done = match for_student {
            true => pc.install_student(file.as_deref()),
            false => pc.install_teacher(on_desktop).map(|()| String::new()),
        };
        later(
            &weak,
            Box::new(move |window| match done {
                Ok(warning) => {
                    window.set_warning(warning.into());
                    window.set_page(Page::Done);
                }
                Err(problem) => fail(window, &problem),
            }),
        );
    }));
}

fn fail(window: &SetupWindow, problem: &str) {
    window.set_problem(format!("Nothing was changed: {problem}.").into());
    window.set_page(if window.get_for_student() { Page::Student } else { Page::Teacher });
}

fn show_file(window: &SetupWindow, path: &Path) {
    // Whoever is an administrator may not know the letter of a network drive.
    let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    match read_enrolment(&path) {
        Ok(file) => {
            window.set_problem(SharedString::new());
            window.set_enrolment(in_words(&file, &TimeZone::system()));
            window.set_file(path.to_string_lossy().as_ref().into());
        }
        Err(error) => {
            window.set_file(SharedString::new());
            window.set_enrolment(Enrolment::default());
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            window.set_problem(format!("“{name}” can't be used: {error}.").into());
        }
    }
}

fn in_words(file: &EnrolmentFile, zone: &TimeZone) -> Enrolment {
    let may = match file.role {
        Role::Viewer => "It may see the screen of this PC, and nothing more.",
        Role::Teacher => {
            "It may see and help on this PC, lock it, share screens, hand out files and set \
             rules for a lesson."
        }
        Role::Admin => {
            "It may do everything: see and help, set rules, look into reports about this PC, run \
             commands and change its settings."
        }
    };
    let mut also = Vec::new();
    if file.may_note_pages {
        also.push("Reports may name every web page that is opened here.");
    }
    if file.may_ask_for_camera {
        also.push("It may ask students to switch their camera on.");
    }
    let until = file.expires.to_zoned_datetime(zone.clone()).strftime("%-d %b %Y, %H:%M");
    Enrolment {
        console: file.console_name.as_str().into(),
        school: file.school.as_str().into(),
        may: may.into(),
        also: also.join(" ").into(),
        until: format!("New PCs can join with this file until {until}.").into(),
    }
}
