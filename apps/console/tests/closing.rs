//! Ends the real program the way Task Manager and `taskkill` do.

use std::{
    process::Command,
    thread,
    time::{Duration, Instant},
};

use tempfile::TempDir;

#[test]
#[ignore = "opens a window"]
fn the_console_ends_when_all_its_windows_are_asked_to_close() {
    let folder = TempDir::new().unwrap();
    let mut console = Command::new(env!("CARGO_BIN_EXE_roomwright-console"))
        .arg("--folder")
        .arg(folder.path())
        .spawn()
        .unwrap();
    let id = console.id().to_string();
    let end = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(status) = console.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > end {
            console.kill().unwrap();
            panic!("the console still runs");
        }
        // Without a window there is nobody to ask yet, and it says so.
        Command::new("taskkill").args(["/pid", &id]).output().unwrap();
        thread::sleep(Duration::from_millis(500));
    };
    assert!(status.success(), "{status}");
}
