//! The command line of a made-up student PC. It knows a few harmless commands, and
//! sees only the made-up student's own files.

use std::{
    collections::VecDeque,
    fmt::Write,
    fs,
    io::{self, Read},
    path::PathBuf,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
};

use jiff::Timestamp;
use rw_proto::{RunningProgram, Shell, TerminalSize, files::safe_name};

use crate::CommandLine;

/// Folders beside those of the student, which they never see.
const HIDDEN: [&str; 3] = ["Recycle Bin", "Incoming", "Drives"];
const LONGEST_LINE: usize = 500;
const LONGEST_FILE: u64 = 64 * 1024;
const MOST_NUMBERS: u32 = 20_000;
const HELP: &str = "\
This PC is made up, so only these commands work here:

  dir            Shows what is in this folder
  cd FOLDER      Goes into a folder, and with .. back out of it
  md FOLDER      Makes a new folder
  type FILE      Shows what a text file says
  echo WORDS     Writes the words
  tasklist       Shows which programs run
  whoami         Says who is signed in
  hostname       Says what this PC is called
  ipconfig       Shows this PC's address
  date, time     Say what day and what time it is
  count NUMBER   Counts, to try out scrolling and copying
  cls            Clears the screen
  exit           Ends the command line
";

/// The PC that a made-up command line is on.
pub struct ShellSetting {
    /// Who is signed in.
    pub user: String,
    /// What the PC is called.
    pub pc: String,
    /// The folder that stands for the student's own one.
    pub home: PathBuf,
    pub programs: Box<dyn Fn() -> Vec<RunningProgram> + Send + Sync>,
}

struct State {
    line: String,
    /// Where in the line the next letter goes, counted in letters.
    at: usize,
    history: Vec<String>,
    /// Which of them is on show. Beyond the last one is the new line.
    recalled: usize,
    /// The folder, seen from home.
    folder: Vec<String>,
    /// The start of a key whose rest hasn't come yet.
    key: String,
}

#[derive(Default)]
struct Written {
    waiting: VecDeque<u8>,
    ended: bool,
}

pub struct SimulatedShell {
    setting: ShellSetting,
    shell: Shell,
    state: Mutex<State>,
    written: Mutex<Written>,
    news: Condvar,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SimulatedShell {
    pub fn open(setting: ShellSetting, shell: Shell) -> Self {
        let opened = Self {
            setting,
            shell,
            state: Mutex::new(State {
                line: String::new(),
                at: 0,
                history: Vec::new(),
                recalled: 0,
                folder: Vec::new(),
                key: String::new(),
            }),
            written: Mutex::default(),
            news: Condvar::new(),
        };
        opened.write(&format!("\x1b]0;{}\x07", shell.label()));
        opened.write("A made-up PC for practising. Type help to see what works here.\n\n");
        opened.prompt(&lock(&opened.state));
        opened
    }

    pub fn has_ended(&self) -> bool {
        lock(&self.written).ended
    }

    fn write(&self, text: &str) {
        lock(&self.written).waiting.extend(text.replace('\n', "\r\n").bytes());
        self.news.notify_all();
    }

    fn prompt(&self, state: &State) {
        let folder = self.shown_folder(state);
        self.write(&match self.shell {
            Shell::CommandPrompt => format!("{folder}>"),
            Shell::PowerShell => format!("PS {folder}> "),
        });
    }

    fn shown_folder(&self, state: &State) -> String {
        let mut shown = format!(r"C:\Users\{}", self.setting.user);
        for part in &state.folder {
            shown.push('\\');
            shown.push_str(part);
        }
        shown
    }

    fn real_folder(&self, state: &State) -> PathBuf {
        let mut real = self.setting.home.clone();
        real.extend(&state.folder);
        real
    }

    // ---- Typing

    fn take(&self, state: &mut State, letter: char) {
        if !state.key.is_empty() {
            state.key.push(letter);
            let is_start = matches!(state.key.as_str(), "\x1b[" | "\x1bO");
            if !is_start && (letter.is_ascii_alphabetic() || letter == '~') {
                let key = std::mem::take(&mut state.key);
                self.special(state, key.trim_start_matches(['\x1b', '[', 'O']));
            }
            return;
        }
        match letter {
            '\x1b' => state.key.push(letter),
            '\r' => {
                self.write("\n");
                let line = std::mem::take(&mut state.line);
                (state.at, state.recalled) = (0, state.history.len());
                self.obey(state, line.trim());
                if !self.has_ended() {
                    self.prompt(state);
                }
            }
            // Ctrl+C gives up on the line.
            '\x03' => {
                state.line.clear();
                (state.at, state.recalled) = (0, state.history.len());
                self.write("^C\n");
                self.prompt(state);
            }
            '\x7f' | '\x08' if state.at > 0 => {
                state.at -= 1;
                let at = place(&state.line, state.at);
                state.line.remove(at);
                self.write("\x08");
                self.write_rest(state);
            }
            letter if !letter.is_control() && state.line.len() < LONGEST_LINE => {
                let at = place(&state.line, state.at);
                state.line.insert(at, letter);
                state.at += 1;
                self.write(&letter.to_string());
                if at + letter.len_utf8() < state.line.len() {
                    self.write_rest(state);
                }
            }
            _ => {}
        }
    }

    /// Writes what comes after the cursor again.
    fn write_rest(&self, state: &State) {
        let rest = &state.line[place(&state.line, state.at)..];
        let back = rest.chars().count();
        self.write(&format!("{rest}\x1b[K{}", "\x08".repeat(back)));
    }

    fn special(&self, state: &mut State, key: &str) {
        let length = state.line.chars().count();
        match key {
            "A" if state.recalled > 0 => self.recall(state, state.recalled - 1),
            "B" if state.recalled < state.history.len() => self.recall(state, state.recalled + 1),
            "C" if state.at < length => self.go_to(state, state.at + 1),
            "D" if state.at > 0 => self.go_to(state, state.at - 1),
            "H" => self.go_to(state, 0),
            "F" => self.go_to(state, length),
            "3~" if state.at < length => {
                let at = place(&state.line, state.at);
                state.line.remove(at);
                self.write_rest(state);
            }
            _ => {}
        }
    }

    fn go_to(&self, state: &mut State, at: usize) {
        let steps = at.abs_diff(state.at);
        let step = if at > state.at { "\x1b[C" } else { "\x1b[D" };
        self.write(&step.repeat(steps));
        state.at = at;
    }

    fn recall(&self, state: &mut State, which: usize) {
        self.go_to(state, 0);
        state.recalled = which;
        state.line = state.history.get(which).cloned().unwrap_or_default();
        state.at = state.line.chars().count();
        self.write(&format!("\x1b[K{}", state.line));
    }

    // ---- Commands

    fn obey(&self, state: &mut State, line: &str) {
        if line.is_empty() {
            return;
        }
        if state.history.last().is_none_or(|last| last != line) {
            state.history.push(line.to_owned());
        }
        state.recalled = state.history.len();
        let (command, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        let name = rest.trim_matches('"');
        let said = match command.to_ascii_lowercase().as_str() {
            "help" => Ok(HELP.into()),
            "dir" | "ls" | "get-childitem" => self.list(state),
            "cd" | "chdir" | "set-location" => self.go_into(state, name),
            "cd.." => self.go_into(state, ".."),
            "md" | "mkdir" => self.make_folder(state, name),
            "type" | "cat" | "get-content" => self.show_file(state, name),
            "echo" | "write-output" => Ok(format!("{rest}\n")),
            "tasklist" | "ps" | "get-process" => Ok(self.programs()),
            "whoami" => {
                let ShellSetting { user, pc, .. } = &self.setting;
                Ok(format!("{pc}\\{user}\n").to_lowercase())
            }
            "hostname" => Ok(format!("{}\n", self.setting.pc)),
            "ipconfig" => Ok("Address  192.0.2.17\nGateway  192.0.2.1\n".into()),
            "date" | "time" | "get-date" => {
                let how = match command.to_ascii_lowercase().as_str() {
                    "date" => "%A, %-d %B %Y\n",
                    "time" => "%H:%M\n",
                    _ => "%A, %-d %B %Y %H:%M:%S\n",
                };
                let zone = jiff::tz::TimeZone::system();
                Ok(Timestamp::now().to_zoned_datetime(zone).strftime(how).to_string())
            }
            "count" => match name.parse() {
                Ok(last) => Ok(count(last)),
                Err(_) => Err("How far? Try count 100.".into()),
            },
            "cls" | "clear" | "clear-host" => Ok("\x1b[2J\x1b[3J\x1b[H".into()),
            "exit" => {
                self.end();
                return;
            }
            _ => Err(format!("{command}: this made-up PC doesn't know that. Type help.")),
        };
        match said {
            Ok(text) => self.write(&text),
            Err(problem) => self.write(&format!("\x1b[91m{problem}\x1b[m\n")),
        }
    }

    fn list(&self, state: &State) -> Result<String, String> {
        let failed = |error: io::Error| error.to_string();
        let mut rows = Vec::new();
        for entry in fs::read_dir(self.real_folder(state)).map_err(failed)?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_hidden = state.folder.is_empty() && HIDDEN.contains(&name.as_str());
            if let Ok(facts) = entry.metadata()
                && !is_hidden
            {
                rows.push((facts.is_file(), name, facts.len()));
            }
        }
        if rows.is_empty() {
            return Ok("There is nothing in this folder.\n".into());
        }
        rows.sort();
        let mut text = String::new();
        for (is_file, name, size) in rows {
            let _ = match is_file {
                true => writeln!(text, "{size:>12}  {name}"),
                false => writeln!(text, "{:>12}  \x1b[96m{name}\x1b[m", "<folder>"),
            };
        }
        Ok(text)
    }

    fn go_into(&self, state: &mut State, name: &str) -> Result<String, String> {
        if name.is_empty() {
            return Ok(format!("{}\n", self.shown_folder(state)));
        }
        let mut folder = state.folder.clone();
        for part in name.split(['\\', '/']).filter(|part| !matches!(*part, "" | ".")) {
            if part == ".." {
                folder.pop().ok_or("Only this student's own folder is made up.")?;
                continue;
            }
            let real = self.setting.home.join(folder.join("\\"));
            let entries = fs::read_dir(real).into_iter().flatten().flatten();
            let is_it = |found: &String| found.to_lowercase() == part.to_lowercase();
            let mut names = entries
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .map(|entry| entry.file_name().to_string_lossy().into_owned());
            folder.push(names.find(is_it).ok_or(format!("There is no folder {name} here."))?);
        }
        state.folder = folder;
        Ok(String::new())
    }

    fn make_folder(&self, state: &State, name: &str) -> Result<String, String> {
        if name.is_empty() || safe_name(name) != name {
            return Err("A folder can't be called that.".into());
        }
        let made = fs::create_dir(self.real_folder(state).join(name));
        made.map(|()| String::new()).map_err(|error| error.to_string())
    }

    fn show_file(&self, state: &State, name: &str) -> Result<String, String> {
        // Only what is in this very folder, so that nothing real can be reached.
        let missing = || format!("There is no file {name} here.");
        if name.is_empty() || name.contains(['\\', '/', ':']) {
            return Err(missing());
        }
        let file = fs::File::open(self.real_folder(state).join(name)).map_err(|_| missing())?;
        let mut bytes = Vec::new();
        file.take(LONGEST_FILE).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
        let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
        let is_fine = |letter: &char| !letter.is_control() || matches!(letter, '\n' | '\t');
        let text: String = text.chars().filter(is_fine).collect();
        Ok(if text.ends_with('\n') { text } else { text + "\n" })
    }

    fn programs(&self) -> String {
        let mut text = String::new();
        for program in (self.setting.programs)() {
            let memory = program.memory_kb.div_ceil(1024);
            let _ = writeln!(text, "{:<28}{memory:>7} MB", program.file);
        }
        text
    }
}

fn count(last: u32) -> String {
    (1..=last.min(MOST_NUMBERS)).fold(String::new(), |mut text, number| {
        let _ = writeln!(text, "{number}");
        text
    })
}

/// Where a letter begins, in bytes.
fn place(line: &str, letter: usize) -> usize {
    line.char_indices().nth(letter).map_or(line.len(), |(at, _)| at)
}

impl CommandLine for SimulatedShell {
    fn read(&self, into: &mut [u8]) -> io::Result<usize> {
        let nothing = |written: &mut Written| written.waiting.is_empty() && !written.ended;
        let written = lock(&self.written);
        let mut written =
            self.news.wait_while(written, nothing).unwrap_or_else(PoisonError::into_inner);
        written.waiting.read(into)
    }

    fn type_in(&self, keys: &str) -> io::Result<()> {
        let mut state = lock(&self.state);
        for letter in keys.chars() {
            if self.has_ended() {
                break;
            }
            self.take(&mut state, letter);
        }
        Ok(())
    }

    fn resize(&self, _size: TerminalSize) {}

    fn end(&self) {
        lock(&self.written).ended = true;
        self.news.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use rw_proto::files::{Folder, Location};

    use super::*;
    use crate::SimulatedDisk;

    fn open(disk: &SimulatedDisk, shell: Shell) -> SimulatedShell {
        let program = RunningProgram {
            name: "Writer".into(),
            file: "writer.exe".into(),
            windows: vec![],
            memory_kb: 2048,
            essential: false,
        };
        let setting = ShellSetting {
            user: "amira".into(),
            pc: "LAB-01".into(),
            home: disk.home().into(),
            programs: Box::new(move || vec![program.clone()]),
        };
        SimulatedShell::open(setting, shell)
    }

    /// What it has written since the last time.
    fn written(shell: &SimulatedShell) -> String {
        let written = std::mem::take(&mut lock(&shell.written).waiting);
        String::from_utf8(written.into()).unwrap()
    }

    fn answer(shell: &SimulatedShell, line: &str) -> String {
        shell.type_in(&format!("{line}\r")).unwrap();
        let text = written(shell).replace("\r\n", "\n").replace("\x1b[K", "");
        let text = text.strip_prefix(&format!("{line}\n")).expect("it repeats what is typed");
        text[..text.rfind('\n').map_or(0, |end| end + 1)].to_owned()
    }

    #[test]
    fn commands_show_the_files_of_the_made_up_student() {
        let disk = SimulatedDisk::new();
        let documents = Location { folder: Folder::Documents, below: "Homework".into() };
        disk.put(&documents, "Quiz.txt", "Rain\r\nfalls").unwrap();
        disk.path(&Location { folder: Folder::Other(r"D:\x".into()), below: String::new() });
        let shell = open(&disk, Shell::CommandPrompt);
        assert!(written(&shell).ends_with("C:\\Users\\amira>"));
        assert_eq!(answer(&shell, "dir"), "    <folder>  \x1b[96mDocuments\x1b[m\n");
        assert_eq!(answer(&shell, r"cd documents\homework"), "");
        assert_eq!(answer(&shell, "cd"), "C:\\Users\\amira\\Documents\\Homework\n");
        assert_eq!(answer(&shell, "dir"), "          11  Quiz.txt\n");
        assert_eq!(answer(&shell, "type quiz.txt"), "Rain\nfalls\n");
        assert_eq!(answer(&shell, "md Week 2"), "");
        assert!(disk.path(&documents).join("Week 2").is_dir());
        assert_eq!(answer(&shell, "WHOAMI"), "lab-01\\amira\n");
        assert_eq!(answer(&shell, "tasklist"), "writer.exe                        2 MB\n");
        assert_eq!(answer(&shell, "echo  Hello, you "), "Hello, you\n");
        assert_eq!(answer(&shell, "count 3"), "1\n2\n3\n");
        for command in ["help", "ipconfig", "hostname", "date", "time"] {
            assert!(!answer(&shell, command).contains("\x1b[91m"), "{command}");
        }
    }

    #[test]
    fn nothing_leads_out_of_the_made_up_folder() {
        let disk = SimulatedDisk::new();
        let shell = open(&disk, Shell::PowerShell);
        assert!(written(&shell).ends_with("PS C:\\Users\\amira> "));
        for command in [
            "cd ..",
            r"cd C:\Windows",
            r"cd ..\..",
            r"type ..\x.txt",
            r"type C:\Windows\win.ini",
            r"md ..\x",
            r"md C:\x",
            "md",
            "format c:",
        ] {
            assert!(answer(&shell, command).starts_with("\x1b[91m"), "{command}");
        }
        assert_eq!(answer(&shell, "cd"), "C:\\Users\\amira\n");
    }

    #[test]
    fn a_line_can_be_corrected_and_repeated() {
        let disk = SimulatedDisk::new();
        let shell = open(&disk, Shell::CommandPrompt);
        written(&shell);
        // "ecko", with the k replaced and something added at the end.
        shell.type_in("ecko\x1b[D\x7fh\x1b[F né!\x7f\r").unwrap();
        assert!(written(&shell).contains("\r\nné\r\n"));
        shell.type_in("nonsense\x03\x1b[A\r").unwrap();
        assert!(written(&shell).contains("\r\nné\r\n"));
        shell.type_in("exit\rdir\r").unwrap();
        assert!(shell.has_ended());
        let mut buffer = [0; 100];
        assert_eq!(shell.read(&mut buffer).unwrap(), "exit\r\n".len());
        assert_eq!(shell.read(&mut buffer).unwrap(), 0);
    }
}
