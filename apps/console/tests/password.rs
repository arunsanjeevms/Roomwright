//! OpenSSH asks this program for the password of a server.

use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
fn the_program_hands_a_password_over_and_ends() {
    let folder = tempfile::tempdir().unwrap();
    let mut program = Command::new(env!("CARGO_BIN_EXE_roomwright-console"))
        // If it opened after all, it wouldn't touch anybody's own data.
        .arg("--folder")
        .arg(folder.path())
        .env("ROOMWRIGHT_ANSWER", "blauer Wal für 7 €")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while program.try_wait().unwrap().is_none() {
        if Instant::now() > end {
            let _ = program.kill();
            panic!("it is still open");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = program.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "blauer Wal für 7 €\n");
    assert_eq!(folder.path().read_dir().unwrap().count(), 0);
}
