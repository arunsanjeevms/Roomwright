//! The installer that people download.

#![windows_subsystem = "windows"]

use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    rc::Rc,
    sync::Arc,
    thread,
};

use roomwright_setup::{
    CONSOLE, FAILED, MISUSED, Packed, SetupError,
    files::Files,
    student::{self, ENROLMENT, When},
    teacher,
    window::{self, Chosen, Half, Opening, Pc},
};
use rw_win::{
    accounts, closing,
    dialogs::{self, FileDialog, Pick},
    launch, network, system,
};
use slint::ComponentHandle;

include!(concat!(env!("OUT_DIR"), "/payload.rs"));

const HELP: &str = "It knows --silent, --desktop-shortcut, --student and --enrol <file>";

#[derive(Default)]
struct Options {
    silent: bool,
    on_desktop: bool,
    for_student: bool,
    enrolment: Option<PathBuf>,
    /// Set by an installer that had to ask for an administrator.
    right_away: bool,
}

impl Options {
    fn read(arguments: impl Iterator<Item = std::ffi::OsString>) -> Result<Self, String> {
        let mut options = Self::default();
        let mut arguments = arguments;
        while let Some(argument) = arguments.next() {
            match argument.to_string_lossy().as_ref() {
                "--silent" => options.silent = true,
                "--desktop-shortcut" => options.on_desktop = true,
                "--student" => options.for_student = true,
                "--right-away" => options.right_away = true,
                "--enrol" => {
                    let file = arguments.next().ok_or("--enrol needs the name of a file")?;
                    options.enrolment = Some(file.into());
                }
                other => return Err(format!("the option {other} is unknown. {HELP}")),
            }
        }
        if !options.for_student && (options.enrolment.is_some() || options.right_away) {
            return Err("an enrolment file is only for a student's PC. Add --student".into());
        }
        if options.for_student && options.on_desktop {
            return Err("a student's PC gets no shortcut on the desktop".into());
        }
        Ok(options)
    }
}

fn main() -> ExitCode {
    let options = match Options::read(env::args_os().skip(1)) {
        Ok(options) => options,
        Err(problem) => {
            // It may be a script that got this wrong, so nobody would close a box.
            let silent = env::args().any(|argument| argument == "--silent");
            return fail(silent, &problem, MISUSED);
        }
    };
    if !options.silent {
        return match show(options) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => fail(false, &format!("{error:#}"), FAILED),
        };
    }
    let done = match options.for_student {
        true => install_student(options.enrolment.as_deref(), When::Needed),
        false => install_teacher(options.on_desktop).map(|()| String::new()),
    };
    match done {
        Ok(warning) => {
            eprintln!("{warning}");
            ExitCode::SUCCESS
        }
        Err(error) => fail(true, &error.to_string(), error.code()),
    }
}

fn fail(silent: bool, problem: &str, code: u8) -> ExitCode {
    // Seen by whoever sends it to a file.
    eprintln!("{problem}.");
    if !silent {
        dialogs::tell("Roomwright can't be installed", &format!("{problem}."));
    }
    code.into()
}

fn packed(names: &'static [&'static str]) -> impl Iterator<Item = &'static Packed> {
    PAYLOAD.iter().filter(|packed| names.contains(&packed.name))
}

fn unpack(names: &'static [&'static str]) -> Result<Files, SetupError> {
    let files = packed(names).map(|packed| Ok((packed.name, packed.unpack()?)));
    let files = files.collect::<Result<Files, SetupError>>()?;
    // It was built without “cargo xtask dist”.
    if files.len() == names.len() { Ok(files) } else { Err(SetupError::Damaged) }
}

fn install_teacher(on_desktop: bool) -> Result<(), SetupError> {
    teacher::install(&teacher::Places::usual()?, &unpack(&teacher::FILES)?, on_desktop)
}

fn install_student(enrolment: Option<&Path>, when: When) -> Result<String, SetupError> {
    if !accounts::is_elevated() {
        return Err(SetupError::NeedsAdministrator);
    }
    let files = unpack(&student::FILES)?;
    student::install(&student::Places::usual()?, &files, enrolment, when, &student::run)
}

/// The one that this program runs on.
struct ThisPc {
    teacher: teacher::Places,
    student: student::Places,
}

fn half(installed: Option<String>, names: &'static [&'static str]) -> Half {
    let size: usize = packed(names).map(|packed| packed.length).sum();
    Half { installed, megabytes: size.div_ceil(1_000_000) }
}

impl Pc for ThisPc {
    fn teacher(&self) -> Half {
        half(self.teacher.installed(), &teacher::FILES)
    }

    fn student(&self) -> Half {
        half(self.student.installed(), &student::FILES)
    }

    fn teacher_folder(&self) -> PathBuf {
        self.teacher.folder.clone()
    }

    fn name(&self) -> String {
        let name = system::computer_name().unwrap_or_default();
        let addresses = network::local_addresses().unwrap_or_default();
        let parts = addresses.iter().map(|own| own.address.to_string());
        [name]
            .into_iter()
            .filter(|name| !name.is_empty())
            .chain(parts)
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn is_administrator(&self) -> bool {
        accounts::is_elevated()
    }

    fn beside_installer(&self) -> Option<PathBuf> {
        Some(env::current_exe().ok()?.parent()?.to_owned())
    }

    fn install_teacher(&self, on_desktop: bool) -> Result<(), String> {
        install_teacher(on_desktop).map_err(|error| error.to_string())
    }

    fn install_student(&self, enrolment: Option<&Path>) -> Result<String, String> {
        install_student(enrolment, When::Always).map_err(|error| error.to_string())
    }

    fn ask_administrator(&self, enrolment: Option<&Path>) -> Result<(), String> {
        let own = env::current_exe().map_err(|error| error.to_string())?;
        let mut arguments = "--student --right-away".to_owned();
        if let Some(file) = enrolment {
            // No name of a file has quotation marks in it.
            arguments.push_str(&format!(" --enrol \"{}\"", file.display()));
        }
        launch::open_as_administrator(&own, &arguments).map_err(|error| error.to_string())
    }

    fn choose_file(&self, chosen: Chosen) {
        let dialog = FileDialog {
            pick: Pick::Open,
            title: "The enrolment file from the teacher's console".into(),
            kind: Some(("Roomwright enrolment file".into(), vec![ENROLMENT.into()])),
        };
        dialog.show(move |file| chosen(file.unwrap_or_default()));
    }

    fn open_console(&self, practice: bool) {
        let arguments = practice.then_some("--practice");
        let started = Command::new(self.teacher.folder.join(CONSOLE)).args(arguments).spawn();
        if let Err(error) = started {
            dialogs::tell("Roomwright didn't start", &format!("{error}."));
        }
    }
}

fn show(options: Options) -> anyhow::Result<()> {
    slint::BackendSelector::new().select()?;
    closing::protect_event_loop();
    let pc = ThisPc { teacher: teacher::Places::usual()?, student: student::Places::usual()? };
    let opening = Opening {
        for_student: options.for_student,
        enrolment: options.enrolment,
        right_away: options.right_away,
        work: |work| drop(thread::spawn(work)),
        later: Arc::new(|window, task| {
            let _ = window.upgrade_in_event_loop(move |window| task(&window));
        }),
        leave: Rc::new(|| {
            let _ = slint::quit_event_loop();
        }),
    };
    let window = window::make(Arc::new(pc), opening)?;
    window.run()?;
    Ok(())
}
