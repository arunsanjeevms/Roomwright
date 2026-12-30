//! A PC that only exists in tests and pictures.

use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};

use jiff::{Timestamp, ToSpan};
use roomwright_setup::window::{Chosen, Half, Opening, Pc, SetupWindow, Task, make};
use rw_link::EnrolmentFile;
use rw_proto::{PublicKey, Role};
use tempfile::TempDir;

/// What was done to the PC, in words.
type Done = Arc<Mutex<Vec<String>>>;

#[derive(Clone, Default)]
pub struct Pretend {
    pub teacher: Option<&'static str>,
    pub student: Option<&'static str>,
    pub is_administrator: bool,
    pub problem: Option<&'static str>,
    pub warning: &'static str,
    /// The file that somebody picks.
    pub picks: Option<PathBuf>,
    pub beside: Option<PathBuf>,
    pub done: Done,
}

impl Pretend {
    fn note(&self, what: &str, file: Option<&Path>) -> Result<(), String> {
        let name = file.and_then(Path::file_name).map(|name| format!(" {}", name.display()));
        self.done.lock().unwrap().push(format!("{what}{}", name.unwrap_or_default()));
        self.problem.map_or(Ok(()), |problem| Err(problem.to_owned()))
    }
}

impl Pc for Pretend {
    fn teacher(&self) -> Half {
        Half { installed: self.teacher.map(str::to_owned), megabytes: 41 }
    }

    fn student(&self) -> Half {
        Half { installed: self.student.map(str::to_owned), megabytes: 44 }
    }

    fn teacher_folder(&self) -> PathBuf {
        r"C:\Users\lind\AppData\Local\Programs\Roomwright".into()
    }

    fn name(&self) -> String {
        "LAB-07, 10.0.4.17".into()
    }

    fn is_administrator(&self) -> bool {
        self.is_administrator
    }

    fn beside_installer(&self) -> Option<PathBuf> {
        self.beside.clone()
    }

    fn install_teacher(&self, on_desktop: bool) -> Result<(), String> {
        self.note(if on_desktop { "teacher, desktop" } else { "teacher" }, None)
    }

    fn install_student(&self, enrolment: Option<&Path>) -> Result<String, String> {
        self.note("student", enrolment).map(|()| self.warning.to_owned())
    }

    fn ask_administrator(&self, enrolment: Option<&Path>) -> Result<(), String> {
        self.note("administrator", enrolment)
    }

    fn choose_file(&self, chosen: Chosen) {
        chosen(self.picks.clone());
    }

    fn open_console(&self, practice: bool) {
        let _ = self.note(if practice { "practice" } else { "console" }, None);
    }
}

pub struct Shown {
    pub window: SetupWindow,
    tasks: Arc<Mutex<Vec<Task>>>,
    done: Done,
}

impl Shown {
    pub fn open(pc: Pretend, for_student: bool, enrolment: Option<PathBuf>, now: bool) -> Self {
        let (tasks, done) = (Arc::new(Mutex::new(Vec::new())), Arc::clone(&pc.done));
        let (queue, left) = (Arc::clone(&tasks), Arc::clone(&pc.done));
        let opening = Opening {
            for_student,
            enrolment,
            right_away: now,
            // The wait for it is in `catch_up`.
            work: |work| work(),
            later: Arc::new(move |_, task| queue.lock().unwrap().push(task)),
            leave: Rc::new(move || left.lock().unwrap().push("leave".into())),
        };
        Self { window: make(Arc::new(pc), opening).unwrap(), tasks, done }
    }

    /// Does what would have come back to the thread of the window by now.
    pub fn catch_up(&self) {
        let tasks = std::mem::take(&mut *self.tasks.lock().unwrap());
        for task in tasks {
            task(&self.window);
        }
    }

    pub fn done(&self) -> Vec<String> {
        std::mem::take(&mut *self.done.lock().unwrap())
    }
}

/// Enrolment files from made-up teachers.
pub struct FromTeachers(TempDir);

impl FromTeachers {
    pub fn new() -> Self {
        Self(TempDir::new().unwrap())
    }

    pub fn folder(&self) -> PathBuf {
        self.0.path().to_owned()
    }

    pub fn file(&self, name: &str, role: Role, hours: i64) -> PathBuf {
        let expires = Timestamp::now() + hours.hours();
        let mut file = EnrolmentFile::new(
            "Hill Road School",
            "Ms Okonkwo, Room 12",
            PublicKey([7; 32]),
            role,
            expires,
        )
        .unwrap();
        file.may_ask_for_camera = role == Role::Teacher;
        let path = self.0.path().join(name);
        fs::write(&path, file.to_text().unwrap()).unwrap();
        path
    }
}

pub const MOMENT: Duration = Duration::from_millis(300);
