//! Makes this program a service of Windows, and takes it out again without leaving
//! anything behind. The installer uses this, and so can an administrator.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, bail, ensure};
use rw_link::EnrolmentFile;
use rw_store::SettingsFile;
use rw_student::StudentSettings;
use rw_win::{
    accounts, firewall, folders,
    services::{self, OwnService},
};

use crate::{
    machine,
    service::{SERVICE_NAME, SETTINGS, add_console},
};

/// What the list of services and the firewall call this.
const TITLE: &str = "Roomwright student PC";
const DESCRIPTION: &str = "Lets the teachers who were added on this PC see its screen and help. \
                           Whoever uses the PC always sees a sign of it.";
/// A service that lasts this long has read its settings and is waiting for consoles.
const STARTED_WELL: Duration = Duration::from_secs(2);

/// What this does to Windows. Tests have one that only remembers.
pub trait Windows {
    fn is_running(&self) -> anyhow::Result<bool>;
    fn stop(&self) -> anyhow::Result<()>;
    /// Returns whether the service goes on running.
    fn start(&self) -> anyhow::Result<bool>;
    /// Has Windows start this program with the PC, or brings that up to date.
    fn add(&self, program: &Path) -> anyhow::Result<()>;
    fn remove(&self) -> anyhow::Result<()>;
    /// Lets consoles reach the program over the network.
    fn open_firewall(&self, program: &Path) -> anyhow::Result<()>;
    fn close_firewall(&self) -> anyhow::Result<()>;
    /// Takes back what rules have changed, and says what didn't work.
    fn undo(&self, folder: &Path) -> Vec<String>;
    /// The folders of everybody who has signed in here.
    fn profiles(&self) -> anyhow::Result<Vec<PathBuf>>;
}

pub struct ThisPc;

impl Windows for ThisPc {
    fn is_running(&self) -> anyhow::Result<bool> {
        Ok(services::is_running(SERVICE_NAME)?)
    }

    fn stop(&self) -> anyhow::Result<()> {
        Ok(services::stop(SERVICE_NAME).map(drop)?)
    }

    fn start(&self) -> anyhow::Result<bool> {
        Ok(services::start_and_watch(SERVICE_NAME, STARTED_WELL)?)
    }

    fn add(&self, program: &Path) -> anyhow::Result<()> {
        // It may do anything on this PC, so nobody else may put another in its place.
        let shared = folders::program_files()?;
        let own =
            program.parent().filter(|own| own.parent() == Some(&shared)).with_context(|| {
                format!("the service can only run from a folder of its own in {}", shared.display())
            })?;
        folders::keep_programs(own)?;
        Ok(services::install(&OwnService {
            name: SERVICE_NAME,
            title: TITLE,
            description: DESCRIPTION,
            // Without the quotation marks, Windows would also try C:\Program.exe.
            command: &format!("\"{}\" service", program.display()),
        })?)
    }

    fn remove(&self) -> anyhow::Result<()> {
        Ok(services::remove(SERVICE_NAME)?)
    }

    fn open_firewall(&self, program: &Path) -> anyhow::Result<()> {
        Ok(firewall::allow(TITLE, DESCRIPTION, program)?)
    }

    fn close_firewall(&self) -> anyhow::Result<()> {
        Ok(firewall::forbid(TITLE)?)
    }

    fn undo(&self, folder: &Path) -> Vec<String> {
        machine::undo(folder)
    }

    fn profiles(&self) -> anyhow::Result<Vec<PathBuf>> {
        Ok(accounts::profiles()?)
    }
}

fn settings(folder: &Path) -> anyhow::Result<StudentSettings> {
    Ok(SettingsFile::new(folder.join(SETTINGS)).load()?.value)
}

/// Whether this very enrolment file was used here before.
pub fn has_used(folder: &Path, file: &EnrolmentFile) -> anyhow::Result<bool> {
    Ok(settings(folder)?.has_used(file))
}

/// Whether the service runs, and has been told about the file if there is one.
pub fn is_done(
    folder: &Path,
    file: Option<&EnrolmentFile>,
    windows: &impl Windows,
) -> anyhow::Result<bool> {
    let settings = settings(folder)?;
    let is_known = match file {
        Some(file) => settings.has_used(file),
        None => !settings.consoles.is_empty(),
    };
    Ok(is_known && windows.is_running()?)
}

/// Adds the console of the file, makes `program` a service and starts it, whether or
/// not all that was done before. Returns what isn't as it should be but doesn't stop
/// the service from working.
pub fn install(
    folder: &Path,
    program: &Path,
    file: Option<EnrolmentFile>,
    windows: &impl Windows,
) -> anyhow::Result<Vec<String>> {
    let was_running = windows.is_running()?;
    // While it runs, it could write its own settings over the new ones.
    windows.stop()?;
    let installed = add(folder, program, file, windows);
    if installed.is_err() && was_running {
        let _ = windows.start();
    }
    installed
}

fn add(
    folder: &Path,
    program: &Path,
    file: Option<EnrolmentFile>,
    windows: &impl Windows,
) -> anyhow::Result<Vec<String>> {
    match file {
        Some(file) => drop(add_console(folder, file)?),
        None => ensure!(
            !settings(folder)?.consoles.is_empty(),
            "nobody could see this PC yet. An enrolment file is needed, which the teacher's \
             console makes"
        ),
    }
    windows.add(program)?;
    let mut warnings = Vec::new();
    // Another firewall may have taken its place, and then it can't be asked.
    if let Err(error) = windows.open_firewall(program) {
        warnings.push(format!(
            "The Windows firewall has no rule for Roomwright ({error:#}). If consoles can't reach \
             this PC, let them through to {}",
            program.display()
        ));
    }
    if !windows.start()? {
        let reason = last_problem(&folder.join("student.log"));
        bail!("the service stopped again right after it was started: {reason}");
    }
    Ok(warnings)
}

/// The last thing in a log that went wrong.
fn last_problem(log: &Path) -> String {
    let log = fs::read(log).unwrap_or_default();
    let log = String::from_utf8_lossy(&log);
    let problem = log.lines().rev().find_map(|line| line.split_once(" ERROR "));
    problem.map_or("it left no reason in its log".to_owned(), |(_, problem)| problem.to_owned())
}

/// Takes the service out of Windows, with everything that it has changed or written.
/// The programs themselves stay. If the rules can't all be taken back, nothing is
/// removed, unless this is to happen `anyway`. Returns what was left behind.
pub fn remove(folder: &Path, anyway: bool, windows: &impl Windows) -> anyhow::Result<Vec<String>> {
    let was_running = windows.is_running()?;
    windows.stop()?;
    let mut left = windows.undo(folder);
    if !left.is_empty() && !anyway {
        if was_running {
            let _ = windows.start();
        }
        bail!("not everything that rules have changed could be taken back: {}", left.join("; "));
    }
    windows.remove()?;
    if let Err(error) = windows.close_firewall() {
        left.push(format!("The rule “{TITLE}” may still be in the Windows firewall ({error:#})"));
    }
    forget_logs(windows);
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(error).with_context(|| format!("deleting {}", folder.display()));
        }
        _ => {}
    }
    if let Some(above) = folder.parent() {
        // Somebody else's things may be in there.
        let _ = fs::remove_dir(above);
    }
    Ok(left)
}

/// Deletes what the agent has written for each user. Only files of the right name and
/// empty folders: whoever may write there could have put a link in their place.
fn forget_logs(windows: &impl Windows) {
    for profile in windows.profiles().unwrap_or_default() {
        let own = profile.join(r"AppData\Local\Roomwright");
        for file in ["agent.log", "agent.old.log"] {
            let _ = fs::remove_file(own.join("Student").join(file));
        }
        for folder in [own.join("Student"), own.join("Incoming"), own] {
            let _ = fs::remove_dir(folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use jiff::{Timestamp, ToSpan};
    use rw_proto::{PublicKey, Role};
    use tempfile::TempDir;

    use super::*;

    /// A PC where nothing really happens.
    #[derive(Default)]
    struct Pretend {
        steps: RefCell<Vec<&'static str>>,
        running: Cell<bool>,
        fails_to_start: bool,
        no_firewall: bool,
        stuck: Vec<String>,
        profiles: Vec<PathBuf>,
    }

    impl Pretend {
        fn note(&self, step: &'static str) {
            self.steps.borrow_mut().push(step);
        }

        fn steps(&self) -> String {
            self.steps.take().join(", ")
        }
    }

    impl Windows for Pretend {
        fn is_running(&self) -> anyhow::Result<bool> {
            Ok(self.running.get())
        }

        fn stop(&self) -> anyhow::Result<()> {
            self.note("stop");
            self.running.set(false);
            Ok(())
        }

        fn start(&self) -> anyhow::Result<bool> {
            self.note("start");
            self.running.set(!self.fails_to_start);
            Ok(self.running.get())
        }

        fn add(&self, program: &Path) -> anyhow::Result<()> {
            assert_eq!(program, Path::new("student.exe"));
            self.note("add");
            Ok(())
        }

        fn remove(&self) -> anyhow::Result<()> {
            self.note("remove");
            Ok(())
        }

        fn open_firewall(&self, _: &Path) -> anyhow::Result<()> {
            self.note("open");
            ensure!(!self.no_firewall, "nobody answers");
            Ok(())
        }

        fn close_firewall(&self) -> anyhow::Result<()> {
            self.note("close");
            ensure!(!self.no_firewall, "nobody answers");
            Ok(())
        }

        fn undo(&self, _: &Path) -> Vec<String> {
            self.note("undo");
            self.stuck.clone()
        }

        fn profiles(&self) -> anyhow::Result<Vec<PathBuf>> {
            Ok(self.profiles.clone())
        }
    }

    fn file(id: u8) -> EnrolmentFile {
        let (room, expires) = (format!("Room {id}"), Timestamp::now() + 48.hours());
        EnrolmentFile::new("Hill Road", room, PublicKey([id; 32]), Role::Teacher, expires).unwrap()
    }

    fn consoles(folder: &Path) -> Vec<String> {
        settings(folder).unwrap().consoles.into_iter().map(|console| console.name).collect()
    }

    /// The folder of the service inside another one.
    fn place() -> (TempDir, PathBuf) {
        let root = TempDir::new().unwrap();
        let folder = root.path().join("Roomwright").join("Student");
        fs::create_dir_all(&folder).unwrap();
        (root, folder)
    }

    #[test]
    fn the_first_time_needs_somebody_who_may_see_the_pc() {
        let ((_root, folder), pc) = (place(), Pretend::default());
        let program = Path::new("student.exe");
        let refused = install(&folder, program, None, &pc).unwrap_err().to_string();
        assert!(refused.contains("enrolment file"), "{refused}");
        assert_eq!(pc.steps(), "stop");

        let (first, second) = (file(1), file(2));
        assert!(!is_done(&folder, Some(&first), &pc).unwrap());
        assert!(install(&folder, program, Some(first.clone()), &pc).unwrap().is_empty());
        assert_eq!(pc.steps(), "stop, add, open, start");
        assert!(is_done(&folder, Some(&first), &pc).unwrap());
        assert!(is_done(&folder, None, &pc).unwrap());
        assert!(!is_done(&folder, Some(&second), &pc).unwrap());

        // Another teacher joins, and later an update comes without any file.
        install(&folder, program, Some(second.clone()), &pc).unwrap();
        install(&folder, program, None, &pc).unwrap();
        assert_eq!(consoles(&folder), ["Room 1", "Room 2"]);
        assert!(is_done(&folder, Some(&first), &pc).unwrap());
        pc.running.set(false);
        assert!(!is_done(&folder, Some(&first), &pc).unwrap());
    }

    #[test]
    fn a_service_that_fails_and_a_missing_firewall_are_told() {
        let (_root, folder) = place();
        let program = Path::new("student.exe");
        let pc = Pretend { fails_to_start: true, ..Default::default() };
        let failed = install(&folder, program, Some(file(1)), &pc).unwrap_err().to_string();
        assert!(failed.contains("no reason"), "{failed}");
        let log = "10:00 ERROR a: old\n10:05 ERROR b: the port is taken\n10:05  INFO c: bye\n";
        fs::write(folder.join("student.log"), log).unwrap();
        let failed = install(&folder, program, None, &pc).unwrap_err().to_string();
        assert!(failed.ends_with("started: b: the port is taken"), "{failed}");

        let pc = Pretend { no_firewall: true, ..Default::default() };
        let warnings = install(&folder, program, None, &pc).unwrap();
        assert!(warnings.len() == 1 && warnings[0].contains("student.exe"), "{warnings:?}");
        assert!(pc.running.get());
    }

    #[test]
    fn removing_leaves_nothing_but_what_belongs_to_others() {
        let (root, folder) = place();
        let home = |name: &str| {
            let own = root.path().join(name).join(r"AppData\Local\Roomwright");
            fs::create_dir_all(own.join("Student")).unwrap();
            fs::write(own.join("Student").join("agent.log"), "a line").unwrap();
            own
        };
        let (student, teacher) = (home("student"), home("teacher"));
        fs::create_dir(student.join("Incoming")).unwrap();
        // This one has the console as well.
        fs::write(teacher.join("console.toml"), "").unwrap();
        let profiles = ["student", "teacher", "nobody"].map(|name| root.path().join(name)).into();
        let pc = Pretend { profiles, ..Default::default() };
        install(&folder, Path::new("student.exe"), Some(file(1)), &pc).unwrap();
        pc.steps();

        assert!(remove(&folder, false, &pc).unwrap().is_empty());
        assert_eq!(pc.steps(), "stop, undo, remove, close");
        assert!(!folder.parent().unwrap().exists());
        assert!(!student.exists());
        assert!(teacher.join("console.toml").exists() && !teacher.join("Student").exists());
        // Twice is no mistake.
        remove(&folder, false, &pc).unwrap();
    }

    #[test]
    fn rules_that_stay_keep_the_service_unless_it_has_to_go() {
        let (_root, folder) = place();
        let pc = Pretend { stuck: vec!["the settings of Leo".into()], ..Default::default() };
        install(&folder, Path::new("student.exe"), Some(file(1)), &pc).unwrap();
        pc.steps();
        let refused = remove(&folder, false, &pc).unwrap_err().to_string();
        assert!(refused.contains("the settings of Leo"), "{refused}");
        assert_eq!(pc.steps(), "stop, undo, start");
        assert!(pc.running.get() && folder.exists());

        assert_eq!(remove(&folder, true, &pc).unwrap(), ["the settings of Leo"]);
        assert_eq!(pc.steps(), "stop, undo, remove, close");
        assert!(!pc.running.get() && !folder.exists());
    }
}
