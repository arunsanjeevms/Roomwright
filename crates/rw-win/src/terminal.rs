//! Command lines without a window, for somebody who types from afar.

use std::{
    env,
    fs::File,
    io::{self, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
    thread,
    time::Duration,
};

use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_TIMEOUT},
        System::{
            Console::{COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole},
            Threading::{
                CREATE_UNICODE_ENVIRONMENT, CreateProcessW, EXTENDED_STARTUPINFO_PRESENT, INFINITE,
                PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess,
                WaitForSingleObject,
            },
        },
    },
    core::{PCWSTR, PWSTR},
};

use crate::{
    Doing, WinError,
    session::{Attributes, command_line, pipe},
    wide,
};

/// How long the program of a command line has to end after it was closed.
const TO_END: Duration = Duration::from_secs(1);

/// Where Windows has its Command Prompt.
pub fn command_prompt() -> PathBuf {
    system_folder().join("cmd.exe")
}

pub fn powershell() -> PathBuf {
    system_folder().join(r"WindowsPowerShell\v1.0\powershell.exe")
}

fn system_folder() -> PathBuf {
    env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), PathBuf::from).join("System32")
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Windows' side of the command line: it draws what programs write.
struct Console {
    open: Mutex<Option<HPCON>>,
    /// The program that was started in it.
    program: OnceLock<Arc<OwnedHandle>>,
}

impl Console {
    /// Every program in it ends, as if someone had closed its window. On older
    /// versions of Windows this waits until all output has been read.
    fn close(&self) {
        let Some(console) = lock(&self.open).take() else { return };
        if let Some(program) = self.program.get().map(Arc::clone) {
            // Windows tells them all to end, but that doesn't reach a program that is
            // only just starting. It would stay for ever, where nobody sees it.
            thread::spawn(move || {
                let program = HANDLE(program.as_raw_handle());
                // SAFETY: the handle stays open until this is over.
                unsafe {
                    if WaitForSingleObject(program, TO_END.as_millis() as u32) == WAIT_TIMEOUT {
                        // If this fails, it has ended just now.
                        let _ = TerminateProcess(program, 1);
                    }
                }
            });
        }
        // SAFETY: it was open until now, and nobody else can get at it any more.
        unsafe { ClosePseudoConsole(console) };
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.close();
    }
}

/// A command line. It ends when this is dropped.
pub struct Terminal {
    console: Arc<Console>,
    input: File,
    output: File,
}

fn coordinates((columns, rows): (u16, u16)) -> COORD {
    let fit = |size: u16| i16::try_from(size).unwrap_or(i16::MAX).max(1);
    COORD { X: fit(columns), Y: fit(rows) }
}

impl Terminal {
    /// Starts a program in a command line of this size, in columns and rows. It has
    /// the rights of this program's own user.
    pub fn open(
        program: &Path,
        arguments: &[&str],
        folder: &Path,
        size: (u16, u16),
    ) -> Result<Self, WinError> {
        let (their_input, our_input) = pipe()?;
        let (our_output, their_output) = pipe()?;
        // SAFETY: Windows makes copies of both handles for itself.
        let console = unsafe {
            let (from, to) = (their_input.as_raw_handle(), their_output.as_raw_handle());
            CreatePseudoConsole(coordinates(size), HANDLE(from), HANDLE(to), 0)
                .doing("opening a command line")?
        };
        let held = Arc::new(Console { open: Mutex::new(Some(console)), program: OnceLock::new() });
        // Otherwise reading would never come to an end.
        drop((their_input, their_output));

        let attributes = Attributes::in_console(console)?;
        let mut startup =
            STARTUPINFOEXW { lpAttributeList: attributes.list(), ..Default::default() };
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        // With no handles here, it takes those of its console and not of this program.
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        let file = wide(program);
        let folder = wide(folder);
        let mut line = command_line(program.as_os_str(), arguments);
        let mut started = PROCESS_INFORMATION::default();
        // SAFETY: every pointer is to a value that outlives the call, and the texts end
        // in a zero. Both handles that come back are owned below.
        let process = unsafe {
            CreateProcessW(
                PCWSTR(file.as_ptr()),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                None,
                PCWSTR(folder.as_ptr()),
                &startup.StartupInfo,
                &mut started,
            )
            .doing("starting the command line")?;
            drop(OwnedHandle::from_raw_handle(started.hThread.0));
            Arc::new(OwnedHandle::from_raw_handle(started.hProcess.0))
        };
        let _ = held.program.set(Arc::clone(&process));

        // The output doesn't end by itself with the program.
        thread::spawn({
            let console = Arc::clone(&held);
            move || {
                // SAFETY: the handle stays open until this is over.
                unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), INFINITE) };
                console.close();
            }
        });
        Ok(Self { console: held, input: File::from(our_input), output: File::from(our_output) })
    }

    /// Waits for something that programs write. 0 means that the command line has
    /// ended. Somebody has to read on until then.
    pub fn read(&self, into: &mut [u8]) -> io::Result<usize> {
        (&self.output).read(into)
    }

    pub fn write(&self, keys: &str) -> io::Result<()> {
        (&self.input).write_all(keys.as_bytes())
    }

    pub fn resize(&self, size: (u16, u16)) -> Result<(), WinError> {
        match &*lock(&self.console.open) {
            // SAFETY: it stays open while the lock is held.
            Some(console) => unsafe { ResizePseudoConsole(*console, coordinates(size)) }
                .doing("changing the size of a command line"),
            None => Ok(()),
        }
    }

    /// Ends every program in it.
    pub fn close(&self) {
        self.console.close();
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// Reads until there is something like this, or the end.
    fn read_until(terminal: &Terminal, seen: &mut String, wanted: &str) {
        let mut buffer = [0; 4096];
        while !seen.contains(wanted) {
            match terminal.read(&mut buffer).unwrap() {
                0 => panic!("it ended after {seen:?}"),
                size => seen.push_str(&String::from_utf8_lossy(&buffer[..size])),
            }
        }
    }

    #[test]
    fn programs_write_and_what_is_typed_gets_there() {
        let folder = tempfile::tempdir().unwrap();
        let terminal = Terminal::open(&command_prompt(), &["/Q"], folder.path(), (100, 20));
        let terminal = terminal.unwrap();
        let mut seen = String::new();
        // It asks what it is talking to, and older versions wait for the answer.
        terminal.write("\x1b[?62;22c").unwrap();
        terminal.write("set /a 1200+34\r").unwrap();
        read_until(&terminal, &mut seen, "1234");
        terminal.resize((60, 10)).unwrap();
        terminal.write("mode con\r").unwrap();
        read_until(&terminal, &mut seen, "60");
        if env::var_os("SHOW_OUTPUT").is_some() {
            println!("{seen:?}");
        }
    }

    #[test]
    fn it_ends_with_its_program() {
        let folder = tempfile::tempdir().unwrap();
        let arguments = ["/C", "echo", "goodbye"];
        let terminal = Terminal::open(&command_prompt(), &arguments, folder.path(), (80, 25));
        let terminal = terminal.unwrap();
        let mut output = Vec::new();
        (&terminal.output).read_to_end(&mut output).unwrap();
        assert!(String::from_utf8_lossy(&output).contains("goodbye"));
        // Too late, but no reason to fall over.
        terminal.resize((60, 10)).unwrap();
        terminal.close();
    }

    #[test]
    fn closing_ends_what_runs_in_it() {
        let folder = tempfile::tempdir().unwrap();
        let terminal = Terminal::open(&command_prompt(), &["/Q", "/K"], folder.path(), (80, 25));
        let terminal = Arc::new(terminal.unwrap());
        let reader = thread::spawn({
            let terminal = Arc::clone(&terminal);
            move || {
                let mut buffer = [0; 4096];
                while terminal.read(&mut buffer).unwrap() > 0 {}
            }
        });
        let start = Instant::now();
        terminal.close();
        reader.join().unwrap();
        // A program keeps the folder that it was started in, until it's gone.
        while let Err(error) = std::fs::remove_dir(folder.path()) {
            assert!(start.elapsed() < Duration::from_secs(8), "it still runs: {error}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_shell_that_does_not_exist_is_an_error() {
        let folder = env::temp_dir();
        assert!(Terminal::open(Path::new(r"C:\nothing\sh.exe"), &[], &folder, (80, 25)).is_err());
        assert!(command_prompt().exists() && powershell().exists());
    }
}
