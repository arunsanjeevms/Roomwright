//! Removes Roomwright. Windows starts it from the list of installed apps.

#![windows_subsystem = "windows"]

use std::{env, fs, process::ExitCode};

use roomwright_setup::{Places, SetupError, uninstall};
use rw_win::dialogs;

const TITLE: &str = "Remove Roomwright";

fn main() -> ExitCode {
    let silent = env::args().skip(1).any(|option| option == "--silent");
    if !silent
        && !dialogs::ask(
            TITLE,
            "Remove the Roomwright teacher console from this PC?\n\nYour room, settings and saved \
             pictures stay where they are, in case you install it again.",
        )
    {
        return ExitCode::SUCCESS;
    }
    match remove() {
        Ok(()) => {
            if !silent {
                dialogs::say(TITLE, "Roomwright has been removed.");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            if !silent {
                dialogs::tell(TITLE, &format!("Nothing was removed: {error}."));
            }
            ExitCode::FAILURE
        }
    }
}

fn remove() -> Result<(), SetupError> {
    let mut places = Places::usual()?;
    let own = env::current_exe().map_err(|source| SetupError::File { path: "".into(), source })?;
    if let Some(folder) = own.parent() {
        places.folder = folder.into();
    }
    // A running program can't be deleted, but it can be moved out of the way.
    // Windows clears the temporary folder by itself.
    let aside = env::temp_dir().join(format!("roomwright-uninstall-{}.exe", std::process::id()));
    let moved = fs::rename(&own, &aside).is_ok();
    let result = uninstall(&places);
    if result.is_err() && moved {
        // Whoever closes the console and tries again needs it in its place.
        let _ = fs::rename(&aside, &own);
    }
    result
}
