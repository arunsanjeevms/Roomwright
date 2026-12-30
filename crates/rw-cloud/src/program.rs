//! Runs programs that Windows brings along, without a window.

use std::{
    ffi::OsStr,
    io::{self, Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread::{self, JoinHandle},
    time::Duration,
};

use rw_win::web::WebError;

use crate::{SendError, storage::Watch};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Nobody reads more of what a program says.
const MOST_WORDS: u64 = 64 * 1024;
const LOOK_AGAIN: Duration = Duration::from_millis(50);

/// One of the programs in Windows' own folder.
pub(crate) fn of_windows(name: &str) -> PathBuf {
    rw_win::folders::windows().join("System32").join(name)
}

pub(crate) struct Finished {
    /// `None` if Windows doesn't know.
    pub(crate) code: Option<i32>,
    pub(crate) output: String,
    pub(crate) complaints: String,
}

impl Finished {
    pub(crate) fn is_good(&self) -> bool {
        self.code == Some(0)
    }
}

/// Runs a program with this text as its input, and waits for its end or until `watch`
/// says that it has to stop.
pub(crate) fn run(
    program: &Path,
    arguments: &[impl AsRef<OsStr>],
    surroundings: &[(&str, &OsStr)],
    input: &str,
    watch: Watch<'_>,
) -> Result<Finished, SendError> {
    let missing = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound => {
            let name = program.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            SendError::NoProgram(name)
        }
        _ => SendError::File(error),
    };
    let mut child = Command::new(program)
        .args(arguments)
        .envs(surroundings.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(missing)?;
    let output = child.stdout.take().map(listen);
    let complaints = child.stderr.take().map(listen);
    if let Some(mut stdin) = child.stdin.take() {
        // A program that has given up already says why in its own words.
        let _ = stdin.write_all(input.as_bytes());
    }
    let code = loop {
        if let Some(status) = child.try_wait().map_err(SendError::File)? {
            break status.code();
        }
        if !watch(0) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(WebError::Stopped.into());
        }
        thread::sleep(LOOK_AGAIN);
    };
    let words = |thread: Option<JoinHandle<Vec<u8>>>| {
        let bytes = thread.and_then(|thread| thread.join().ok()).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    Ok(Finished { code, output: words(output), complaints: words(complaints) })
}

fn listen(mut from: impl Read + Send + 'static) -> JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut heard = Vec::new();
        let _ = from.by_ref().take(MOST_WORDS).read_to_end(&mut heard);
        // It must not get stuck because nobody listens any more.
        let _ = io::copy(&mut from, &mut io::sink());
        heard
    })
}
