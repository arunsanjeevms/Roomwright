//! Ends the real program the way Task Manager and `taskkill` do.

use std::{
    path::Path,
    process::{Command, ExitStatus},
    thread,
    time::{Duration, Instant},
};

use roomwright_console::profiles::{FIRST, Profiles};
use tempfile::TempDir;

/// Starts the console and asks all its windows to close until it ends.
fn open_and_close(folder: &Path) -> ExitStatus {
    let mut console = Command::new(env!("CARGO_BIN_EXE_roomwright-console"))
        .arg("--folder")
        .arg(folder)
        .spawn()
        .unwrap();
    let id = console.id().to_string();
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(status) = console.try_wait().unwrap() {
            return status;
        }
        if Instant::now() > end {
            console.kill().unwrap();
            panic!("the console still runs");
        }
        // Without a window there is nobody to ask yet, and it says so.
        Command::new("taskkill").args(["/pid", &id]).output().unwrap();
        thread::sleep(Duration::from_millis(500));
    }
}

#[test]
#[ignore = "opens a window"]
fn the_console_ends_when_all_its_windows_are_asked_to_close() {
    let folder = TempDir::new().unwrap();
    let status = open_and_close(folder.path());
    assert!(status.success(), "{status}");
    assert!(folder.path().join("console.toml").is_file(), "it has opened a console");
}

#[test]
#[ignore = "opens a window"]
fn nothing_opens_for_somebody_who_doesnt_sign_in() {
    let folder = TempDir::new().unwrap();
    let profiles = Profiles::new(folder.path());
    let identity = profiles.open(FIRST, "").unwrap();
    profiles.set_password(FIRST, &identity, Some("blue whale 7")).unwrap();
    let status = open_and_close(folder.path());
    assert!(status.success(), "{status}");
    assert!(
        !folder.path().join("console.toml").exists()
            && !folder.path().join("actions.redb").exists()
    );
}
