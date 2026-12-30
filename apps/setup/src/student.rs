//! The program for a student's PC. It serves everybody who signs in there, so it needs
//! an administrator, once.
//!
//! What changes Windows is in the student program itself. The installer only puts it in
//! place and then has it do the rest.

use std::{
    ffi::OsStr,
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use jiff::Timestamp;
use rw_link::EnrolmentFile;
use rw_win::{
    folders,
    programs::{self, Entry, List},
};
use zeroize::Zeroizing;

use crate::{
    AGENT, LICENCE, PUBLISHER, STUDENT, SetupError, UNINSTALLER, VERSION, WEBSITE,
    files::{Files, Swap, clear_up, has_all, remove, remove_if_empty},
};

const ID: &str = "RoomwrightStudent";
/// Everything that belongs in the folder.
pub const FILES: [&str; 4] = [STUDENT, AGENT, UNINSTALLER, LICENCE];
/// How names of enrolment files end.
pub const ENROLMENT: &str = "rwenrol";
/// Windows would open a black window for the program otherwise.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug)]
pub struct Places {
    pub folder: PathBuf,
    pub list: List,
}

impl Places {
    pub fn usual() -> Result<Self, SetupError> {
        let folder = folders::program_files()?.join("Roomwright");
        Ok(Self { folder, list: List::of_this_pc() })
    }

    /// The version that is installed already, if any.
    pub fn installed(&self) -> Option<String> {
        let (version, folder) = programs::registered(&self.list, ID).ok()??;
        folder.join(STUDENT).is_file().then_some(version)
    }
}

/// Runs the student program. Returns what it warns of, or fails with its reason.
pub type Run<'a> = &'a dyn Fn(&Path, &[&OsStr]) -> Result<String, SetupError>;

/// The real way to do that.
pub fn run(program: &Path, arguments: &[&OsStr]) -> Result<String, SetupError> {
    let done = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(SetupError::file(program))?;
    let said = String::from_utf8_lossy(&done.stderr).trim().to_owned();
    if done.status.success() {
        return Ok(said);
    }
    let reason = match said.trim_end_matches('.') {
        "" => format!("{STUDENT} ended with {}", done.status),
        said => said.to_owned(),
    };
    Err(SetupError::Student(reason))
}

/// When to do something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    /// Because somebody asked for it. This also repairs what is there.
    Always,
    /// Only if something is missing or older. A script may run at every start of the PC,
    /// long after its enrolment file has expired.
    Needed,
}

/// Installs or updates, and lets the console of the enrolment file see this PC. An
/// update can do without the file. Returns warnings. If it fails, the version from
/// before runs again.
pub fn install(
    places: &Places,
    files: &Files,
    enrolment: Option<&Path>,
    when: When,
    run: Run,
) -> Result<String, SetupError> {
    let program = places.folder.join(STUDENT);
    let with_file = |first: &'static str| {
        let mut arguments = vec![OsStr::new(first)];
        if let Some(enrolment) = enrolment {
            arguments.extend([OsStr::new("--enrol"), enrolment.as_os_str()]);
        }
        arguments
    };
    let is_same = places.installed().as_deref() == Some(VERSION) && has_all(&places.folder, files);
    if when == When::Needed && is_same && run(&program, &with_file("check")).is_ok() {
        return Ok(String::new());
    }

    let swap = Swap::make(&places.folder, files)?;
    let mut arguments = with_file("install");
    if when == When::Needed {
        arguments.push(OsStr::new("--once"));
    }
    let done = run(&program, &arguments).and_then(|warnings| {
        register(places, files)?;
        Ok(warnings)
    });
    match done {
        Ok(warnings) => {
            swap.keep();
            Ok(warnings)
        }
        Err(error) => {
            let was_there = swap.is_update();
            if !was_there {
                let _ = run(&program, &["remove", "--anyway"].map(OsStr::new));
            }
            swap.undo();
            if was_there {
                let _ = run(&program, &[OsStr::new("install")]);
            } else {
                let _ = remove_if_empty(&places.folder);
            }
            Err(error)
        }
    }
}

fn register(places: &Places, files: &Files) -> Result<(), SetupError> {
    let uninstaller = places.folder.join(UNINSTALLER);
    let size: usize = files.iter().map(|(_, bytes)| bytes.len()).sum();
    let entry = Entry {
        name: "Roomwright student PC".into(),
        version: VERSION.into(),
        publisher: PUBLISHER.into(),
        website: WEBSITE.into(),
        folder: places.folder.clone(),
        icon: places.folder.join(STUDENT),
        remove: format!("\"{}\" --student", uninstaller.display()),
        remove_quietly: format!("\"{}\" --student --silent", uninstaller.display()),
        size_kb: (size / 1024) as u32,
    };
    Ok(programs::register(&places.list, ID, &entry)?)
}

/// Takes the service out of Windows, puts back what rules have changed, and deletes
/// the programs with everything they have written. Returns what was left behind.
///
/// If something can't be put back, nothing is removed unless it is to happen `anyway`.
pub fn uninstall(places: &Places, anyway: bool, run: Run) -> Result<String, SetupError> {
    let program = places.folder.join(STUDENT);
    let is_there = program.is_file();
    if !is_there && !places.folder.exists() {
        programs::unregister(&places.list, ID)?;
        return Ok(String::new());
    }
    let left = if is_there {
        let arguments: &[&str] = if anyway { &["remove", "--anyway"] } else { &["remove"] };
        let arguments: Vec<&OsStr> = arguments.iter().map(OsStr::new).collect();
        run(&program, &arguments)?
    } else if anyway {
        String::new()
    } else {
        return Err(SetupError::Incomplete);
    };
    for name in FILES {
        remove(&places.folder.join(name))?;
    }
    clear_up(&places.folder);
    programs::unregister(&places.list, ID)?;
    remove_if_empty(&places.folder)?;
    Ok(left)
}

/// Reads an enrolment file, and checks that it can still be used.
pub fn read_enrolment(path: &Path) -> Result<EnrolmentFile, SetupError> {
    let text = fs::read_to_string(path).map(Zeroizing::new).map_err(SetupError::file(path))?;
    Ok(EnrolmentFile::from_text(&text, Timestamp::now())?)
}

/// The only enrolment file in a folder that can be used, such as on the USB stick that
/// the installer is on too.
pub fn enrolment_in(folder: &Path) -> Option<PathBuf> {
    let mut found = fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|end| end.eq_ignore_ascii_case(ENROLMENT)))
        .filter(|path| read_enrolment(path).is_ok());
    found.next().filter(|_| found.next().is_none())
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use jiff::ToSpan;
    use rw_proto::{PublicKey, Role};

    use super::*;
    use crate::testing::{Pc, program_that_waits};

    fn payload(student: &[u8]) -> Files {
        vec![
            (STUDENT, student.to_vec()),
            (AGENT, b"a".to_vec()),
            (UNINSTALLER, b"u".to_vec()),
            (LICENCE, b"l".to_vec()),
        ]
    }

    /// Remembers what the student program was told, with the version that heard it.
    #[derive(Default)]
    struct Told {
        orders: RefCell<Vec<String>>,
        refuses: Cell<&'static str>,
    }

    impl Told {
        fn run(&self, program: &Path, arguments: &[&OsStr]) -> Result<String, SetupError> {
            let version = String::from_utf8(fs::read(program).unwrap()).unwrap();
            let words: Vec<_> = arguments.iter().map(|word| word.to_string_lossy()).collect();
            let order = format!("{version}: {}", words.join(" "));
            let is_refused =
                !self.refuses.get().is_empty() && order.starts_with(self.refuses.get());
            self.orders.borrow_mut().push(order);
            if is_refused { Err(SetupError::Student("no".into())) } else { Ok("careful".into()) }
        }

        fn orders(&self) -> Vec<String> {
            self.orders.take()
        }
    }

    #[test]
    fn installing_updating_and_removing_leaves_nothing_behind() {
        let (pc, told) = (Pc::new(), Told::default());
        let run = |program: &Path, arguments: &[&OsStr]| told.run(program, arguments);
        let file = Path::new(r"X:\lab.rwenrol");
        let install = |files: &[u8], file, when| {
            super::install(&pc.student, &payload(files), file, when, &run)
        };
        assert_eq!(pc.student.installed(), None);
        assert_eq!(install(b"1", Some(file), When::Always).unwrap(), "careful");
        assert_eq!(told.orders(), [r"1: install --enrol X:\lab.rwenrol"]);
        assert_eq!(pc.student.installed().as_deref(), Some(VERSION));
        assert_eq!(pc.files(), ["LICENSE.txt", AGENT, STUDENT, UNINSTALLER]);

        install(b"2", None, When::Always).unwrap();
        assert_eq!(told.orders(), ["2: install"]);
        assert_eq!(pc.files().len(), 4);

        uninstall(&pc.student, false, &run).unwrap();
        assert_eq!(told.orders(), ["2: remove"]);
        assert!(pc.files().is_empty() && !pc.student.folder.exists());
        assert_eq!(pc.student.installed(), None);
        // Twice is no mistake.
        uninstall(&pc.student, false, &run).unwrap();
        assert!(told.orders().is_empty());
    }

    #[test]
    fn a_script_can_run_again_and_again() {
        let (pc, told) = (Pc::new(), Told::default());
        let run = |program: &Path, arguments: &[&OsStr]| told.run(program, arguments);
        let file = Some(Path::new("lab.rwenrol"));
        let install =
            |files: &[u8]| super::install(&pc.student, &payload(files), file, When::Needed, &run);
        install(b"1").unwrap();
        assert_eq!(told.orders(), ["1: install --enrol lab.rwenrol --once"]);
        install(b"1").unwrap();
        assert_eq!(told.orders(), ["1: check --enrol lab.rwenrol"]);
        // Something isn't as it should be.
        told.refuses.set("1: check");
        install(b"1").unwrap();
        assert_eq!(told.orders().len(), 2);
        // A file is damaged, or another version comes.
        fs::write(pc.student.folder.join(AGENT), "?").unwrap();
        install(b"1").unwrap();
        install(b"2").unwrap();
        let orders = told.orders();
        assert!(orders.iter().all(|order| order.contains("install")), "{orders:?}");
        assert_eq!(fs::read(pc.student.folder.join(AGENT)).unwrap(), b"a");
    }

    #[test]
    fn what_fails_leaves_everything_as_it_was() {
        let (pc, told) = (Pc::new(), Told::default());
        let run = |program: &Path, arguments: &[&OsStr]| told.run(program, arguments);
        let install =
            |files: &[u8]| super::install(&pc.student, &payload(files), None, When::Always, &run);
        told.refuses.set("1: install");
        assert_eq!(install(b"1").unwrap_err().to_string(), "no");
        assert_eq!(told.orders(), ["1: install", "1: remove --anyway"]);
        assert!(pc.files().is_empty() && pc.student.installed().is_none());

        install(b"2").unwrap();
        assert!(install(b"1").is_err());
        assert_eq!(told.orders(), ["2: install", "1: install", "2: install"]);
        assert_eq!(fs::read(pc.student.folder.join(STUDENT)).unwrap(), b"2");
        assert_eq!(pc.files().len(), 4);
    }

    #[test]
    fn rules_that_cant_be_taken_back_keep_it_here_until_told_otherwise() {
        let (pc, told) = (Pc::new(), Told::default());
        let run = |program: &Path, arguments: &[&OsStr]| told.run(program, arguments);
        install(&pc.student, &payload(b"1"), None, When::Always, &run).unwrap();
        told.orders();
        told.refuses.set("1: remove");
        assert!(uninstall(&pc.student, false, &run).is_err());
        assert_eq!((pc.files().len(), pc.student.installed().is_some()), (4, true));
        told.refuses.set("");
        assert_eq!(uninstall(&pc.student, true, &run).unwrap(), "careful");
        assert_eq!(told.orders(), ["1: remove", "1: remove --anyway"]);
        assert!(pc.files().is_empty());

        install(&pc.student, &payload(b"1"), None, When::Always, &run).unwrap();
        fs::remove_file(pc.student.folder.join(STUDENT)).unwrap();
        assert!(matches!(uninstall(&pc.student, false, &run), Err(SetupError::Incomplete)));
        uninstall(&pc.student, true, &run).unwrap();
        assert!(pc.files().is_empty());
    }

    /// The service goes on until the new program takes over.
    #[test]
    fn a_running_program_can_be_replaced() {
        let pc = Pc::new();
        let fine = |_: &Path, _: &[&OsStr]| Ok(String::new());
        let files = payload(&program_that_waits());
        install(&pc.student, &files, None, When::Always, &fine).unwrap();
        let mut running = Command::new(pc.student.folder.join(STUDENT))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let failed =
            install(&pc.student, &payload(b"new"), None, When::Always, &|_, order| match order
                == ["install"]
            {
                true => Err(SetupError::Student("no".into())),
                false => Ok(String::new()),
            });
        let still_there = has_all(&pc.student.folder, &files);
        let updated = install(&pc.student, &payload(b"new"), None, When::Always, &fine);
        running.kill().unwrap();
        running.wait().unwrap();
        assert!(failed.is_err() && still_there);
        updated.unwrap();
        assert!(has_all(&pc.student.folder, &payload(b"new")));
        uninstall(&pc.student, false, &fine).unwrap();
        assert!(pc.files().is_empty(), "{:?}", pc.files());
    }

    #[test]
    fn what_the_student_program_says_is_passed_on() {
        let shell = folders::windows().join(r"System32\cmd.exe");
        let run = |command: &str| run(&shell, &["/c", command].map(OsStr::new));
        assert_eq!(run("echo fine").unwrap(), "");
        assert_eq!(run("echo careful 1>&2").unwrap(), "careful");
        let refused = run("echo no way. 1>&2 & exit 1").unwrap_err();
        assert_eq!(refused.to_string(), "no way");
        assert!(run("exit 3").unwrap_err().to_string().contains('3'));
        assert!(super::run(Path::new(r"X:\nothing.exe"), &[]).is_err());
    }

    #[test]
    fn the_only_enrolment_file_beside_the_installer_is_found() {
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, expires| {
            let file = EnrolmentFile::new(
                "Hill Road",
                "Room 12",
                PublicKey([7; 32]),
                Role::Admin,
                expires,
            );
            let path = folder.path().join(name);
            fs::write(&path, file.unwrap().to_text().unwrap()).unwrap();
            path
        };
        let later = Timestamp::now() + 2.hours();
        assert_eq!(enrolment_in(folder.path()), None);
        write("old.rwenrol", Timestamp::now() - 2.hours());
        fs::write(folder.path().join("odd.rwenrol"), "?").unwrap();
        write("notes.txt", later);
        assert_eq!(enrolment_in(folder.path()), None);
        let good = write("Room 12.RWENROL", later);
        assert_eq!(enrolment_in(folder.path()), Some(good.clone()));
        assert_eq!(read_enrolment(&good).unwrap().console_name, "Room 12");
        write("Room 13.rwenrol", later);
        assert_eq!(enrolment_in(folder.path()), None);
        assert!(read_enrolment(&folder.path().join("old.rwenrol")).is_err());
    }
}
