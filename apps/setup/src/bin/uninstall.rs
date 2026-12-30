//! Removes Roomwright. Windows starts it from the list of installed apps.

#![windows_subsystem = "windows"]

use std::{env, fs, path::Path, process::ExitCode};

use roomwright_setup::{FAILED, MISUSED, SetupError, student, teacher};
use rw_win::{accounts, dialogs, files::delete_at_next_start, launch};

const TITLE: &str = "Remove Roomwright";

#[derive(Default)]
struct Options {
    silent: bool,
    for_student: bool,
    /// Also if something that rules have changed can't be taken back.
    anyway: bool,
    /// Set by an uninstaller that had to ask for an administrator.
    is_agreed: bool,
}

fn main() -> ExitCode {
    let mut options = Options::default();
    for argument in env::args().skip(1) {
        match argument.as_str() {
            "--silent" => options.silent = true,
            "--student" => options.for_student = true,
            "--anyway" => options.anyway = true,
            "--agreed" => options.is_agreed = true,
            _ => return MISUSED.into(),
        }
    }
    if options.for_student { remove_student(options) } else { remove_teacher(options.silent) }
}

fn remove_teacher(silent: bool) -> ExitCode {
    let question = "Remove the Roomwright teacher console from this PC?\n\nYour room, settings \
                    and saved pictures stay where they are, in case you install it again.";
    if !silent && !dialogs::ask(TITLE, question) {
        return ExitCode::SUCCESS;
    }
    let work = |own: &Path| {
        let mut places = teacher::Places::usual()?;
        places.folder = own.parent().unwrap_or(own).into();
        teacher::uninstall(&places).map(|()| String::new())
    };
    match out_of_the_way(work) {
        Ok(_) => gone(silent, ""),
        Err(error) => failed(silent, &format!("Nothing was removed: {error}."), &error),
    }
}

fn remove_student(options: Options) -> ExitCode {
    let Options { silent, mut anyway, is_agreed, .. } = options;
    let question = "Remove Roomwright from this student's PC?\n\nTeachers can't see it or help on \
                    it any more. Rules are taken back, and the notes and settings that Roomwright \
                    keeps here are deleted.";
    if !silent && !is_agreed && !dialogs::ask(TITLE, question) {
        return ExitCode::SUCCESS;
    }
    if !accounts::is_elevated() {
        return ask_administrator(silent);
    }
    loop {
        let work = |own: &Path| {
            let mut places = student::Places::usual()?;
            places.folder = own.parent().unwrap_or(own).into();
            student::uninstall(&places, anyway, &student::run)
        };
        match out_of_the_way(work) {
            Ok(left) => return gone(silent, &left),
            Err(error) if silent || anyway => {
                return failed(silent, &format!("It could not be removed: {error}."), &error);
            }
            Err(error) => {
                let question = format!(
                    "Nothing was removed: {error}.\n\nRemove Roomwright anyway? What rules have \
                     changed on this PC may then stay as it is."
                );
                if !dialogs::ask(TITLE, &question) {
                    return FAILED.into();
                }
                anyway = true;
            }
        }
    }
}

/// Starts this program once more with more rights, and leaves the rest to that.
fn ask_administrator(silent: bool) -> ExitCode {
    let refused = SetupError::NeedsAdministrator;
    if silent {
        return refused.code().into();
    }
    let started = env::current_exe().map_err(|error| error.to_string()).and_then(|own| {
        launch::open_as_administrator(&own, "--student --agreed").map_err(|error| error.to_string())
    });
    match started {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => failed(silent, &format!("Nothing was removed: {error}."), &refused),
    }
}

fn gone(silent: bool, left: &str) -> ExitCode {
    if !silent && left.is_empty() {
        dialogs::say(TITLE, "Roomwright has been removed.");
    } else if !silent {
        dialogs::tell(
            TITLE,
            &format!("Roomwright has been removed, but not everything:\n\n{left}"),
        );
    }
    ExitCode::SUCCESS
}

fn failed(silent: bool, text: &str, error: &SetupError) -> ExitCode {
    if !silent {
        dialogs::tell(TITLE, text);
    }
    error.code().into()
}

/// A running program can't be deleted, but it can be moved out of the way. `work` is
/// told where this program was before.
fn out_of_the_way(
    work: impl FnOnce(&Path) -> Result<String, SetupError>,
) -> Result<String, SetupError> {
    let own = env::current_exe().map_err(|source| SetupError::File { path: "".into(), source })?;
    let aside = env::temp_dir().join(format!("roomwright-uninstall-{}.exe", std::process::id()));
    let moved = fs::rename(&own, &aside).is_ok();
    let result = work(&own);
    if moved {
        match result {
            // Only an administrator can have that. Windows clears the temporary folder by
            // itself as well, sooner or later.
            Ok(_) => drop(delete_at_next_start(&aside)),
            // Whoever tries again needs it in its place.
            Err(_) => drop(fs::rename(&aside, &own)),
        }
    }
    result
}
