#![windows_subsystem = "windows"]

use std::{process::ExitCode, sync::Mutex};

use roomwright_student::{Practice, agent};
use rw_win::folders;

fn main() -> ExitCode {
    // Without a log file the agent still works.
    if let Ok(folder) = folders::local_app_data()
        && let Ok(file) = rw_store::open_log(&folder.join("Roomwright").join("Student"), "agent")
    {
        let _ = tracing_subscriber::fmt().with_ansi(false).with_writer(Mutex::new(file)).try_init();
    }
    let has = |option: &str| std::env::args().any(|argument| argument == option);
    let practice = Practice { careful: has("--practice"), test_picture: has("--test-picture") };
    match agent::run(practice) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error:#}");
            ExitCode::FAILURE
        }
    }
}
