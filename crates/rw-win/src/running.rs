//! The programs that someone is running on this PC, and how to close them.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ffi::OsStr,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    thread,
    time::{Duration, Instant, SystemTime},
};

use rw_proto::RunningProgram;
use windows::{
    Win32::{
        Foundation::{E_ACCESSDENIED, FILETIME, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM},
        Graphics::Dwm::{DWM_CLOAKED_SHELL, DWMWA_CLOAKED, DwmGetWindowAttribute},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            ProcessStatus::{
                GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
            },
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                GetCurrentProcessId, GetProcessTimes, OpenProcess,
                PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
                TerminateProcess, WaitForSingleObject,
            },
        },
        UI::WindowsAndMessaging::{
            EnumWindows, GW_OWNER, GWL_EXSTYLE, GetClassNameW, GetWindow, GetWindowLongPtrW,
            GetWindowTextW, IsWindowVisible, PostMessageW, WINDOW_EX_STYLE, WM_CLOSE,
            WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
        },
    },
    core::BOOL,
};

use crate::{
    Doing, WinError, folders,
    system::{description, inner_process, names_in, process_of, process_path},
};

/// How long programs get to close before the answer goes out. One that asks whether
/// to save takes as long as the person does.
const PATIENCE: Duration = Duration::from_secs(2);
const LOOK_AGAIN: Duration = Duration::from_millis(50);
/// Nobody reads more than this many titles, or longer ones.
const MOST_TITLES: usize = 20;
const LONGEST_TITLE: usize = 200;
/// The desktop and the taskbar belong to it too. Ending it would take them away.
const SHELL: &str = "explorer.exe";
/// Store apps show themselves in frames of this class, which belong to Windows.
const FRAME: &str = "ApplicationFrameWindow";
/// What Windows covers the screen with, and what Store apps have inside a frame.
const NOT_FOR_PEOPLE: [&str; 5] =
    ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow"];

/// Every message is the end of a sentence about this PC.
#[derive(Debug, thiserror::Error)]
pub enum CloseError {
    #[error("{0} isn't running here")]
    NotRunning(String),
    #[error("{0} belongs to Windows or to Roomwright and can't be closed")]
    Essential(String),
    #[error("{0} has no window. It can only be closed by force")]
    NoWindow(String),
    #[error("{0} runs with administrator rights, which this user can't close")]
    Shielded(String),
    #[error(transparent)]
    Windows(#[from] WinError),
}

/// How closing a program went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Closing {
    /// What people call it.
    pub name: String,
    /// Copies that are still there, perhaps asking whether to save.
    pub left: u32,
}

/// What runs in this session, one entry for each program. Those with a window come
/// first.
pub fn programs() -> Result<Vec<RunningProgram>, WinError> {
    let mut programs: Vec<_> = look()?.into_values().map(Group::describe).collect();
    programs.sort_by_cached_key(|program| {
        (program.windows.is_empty(), program.name.to_lowercase(), program.file.clone())
    });
    Ok(programs)
}

/// One copy of a program that has a window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InWindow {
    pub process: u32,
    pub started: SystemTime,
    /// What people call it.
    pub name: String,
    /// Its file, such as "notepad.exe".
    pub file: String,
    pub path: String,
    /// The name of the product, as written in the file.
    pub product: Option<String>,
}

/// Finds out who has a window. It remembers names, because reading them takes a while.
#[derive(Default)]
pub struct WindowWatcher {
    names: HashMap<String, (Option<String>, Option<String>)>,
}

impl WindowWatcher {
    /// Everything with a window in this session that can be looked at.
    pub fn programs(&mut self) -> Result<Vec<InWindow>, WinError> {
        let mut seen = BTreeSet::new();
        let mut found = Vec::new();
        for Window { process, .. } in windows()? {
            if !seen.insert(process) {
                continue;
            }
            // One that has just ended is of no interest any more.
            let Some((path, started)) = process_path(process).zip(start_of(process)) else {
                continue;
            };
            let names = self.names.entry(path.clone()).or_insert_with_key(|path| names_in(path));
            let (description, product) = names.clone();
            let part = |part: Option<&OsStr>| part.unwrap_or_default().to_string_lossy().into();
            let file: String = part(Path::new(&path).file_name());
            let name = description.unwrap_or_else(|| part(Path::new(&path).file_stem()));
            found.push(InWindow { process, started, name, file, path, product });
        }
        Ok(found)
    }
}

/// Asks one copy of a program to end by closing its windows, or ends it at once.
pub fn end_copy(process: u32, force: bool) -> Result<(), CloseError> {
    let ended = if force {
        end(process)
    } else {
        let windows = windows()?.into_iter().filter(|window| window.process == process);
        let asked: Vec<_> = windows.map(|window| window.ask_to_close()).collect();
        asked.into_iter().collect()
    };
    match ended {
        Err(error) if error.code() == E_ACCESSDENIED => Err(CloseError::Shielded("it".into())),
        ended => Ok(ended.doing("closing a program")?),
    }
}

/// When a program was started.
fn start_of(process: u32) -> Option<SystemTime> {
    let [mut started, mut ended, mut inside, mut own] = [FILETIME::default(); 4];
    // SAFETY: the handle is owned right away, and every pointer outlives the call.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let handle = OwnedHandle::from_raw_handle(handle.0);
        let handle = HANDLE(handle.as_raw_handle());
        GetProcessTimes(handle, &mut started, &mut ended, &mut inside, &mut own).ok()?;
    }
    moment(started)
}

/// A date as Windows writes it.
pub(crate) fn moment(time: FILETIME) -> Option<SystemTime> {
    /// From the start of the year 1601, where Windows begins to count, to that of 1970.
    const BEFORE_1970: Duration = Duration::from_secs(11_644_473_600);
    let steps = u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    let since_1601 = Duration::from_micros(steps / 10);
    since_1601.checked_sub(BEFORE_1970).map(|since_1970| SystemTime::UNIX_EPOCH + since_1970)
}

/// Closes every copy of a program in this session, such as "notepad.exe", and waits
/// a moment for it. Unless it is forced, the program may first ask whether to save.
pub fn close(file: &str, force: bool) -> Result<Closing, CloseError> {
    close_within(PATIENCE, file, force)
}

fn close_within(patience: Duration, file: &str, force: bool) -> Result<Closing, CloseError> {
    let key = file.to_lowercase();
    let Some(group) = look()?.remove(&key) else {
        return Err(CloseError::NotRunning(file.to_owned()));
    };
    let name = group.name();
    if group.is_essential() {
        return Err(CloseError::Essential(name));
    }
    let force = force && key != SHELL;
    let asked = if force {
        group.processes.iter().map(|process| end(*process)).collect()
    } else if group.windows.is_empty() {
        return Err(CloseError::NoWindow(name));
    } else {
        group.windows.iter().map(Window::ask_to_close).collect::<Vec<_>>()
    };
    if asked.into_iter().any(|result| result.is_err_and(|error| error.code() == E_ACCESSDENIED)) {
        return Err(CloseError::Shielded(name));
    }

    let deadline = Instant::now() + patience;
    loop {
        let left = look()?.get(&key).map_or(0, |group| group.count(force));
        if left == 0 || Instant::now() >= deadline {
            return Ok(Closing { name, left });
        }
        thread::sleep(LOOK_AGAIN);
    }
}

/// Every copy of one program.
struct Group {
    file: String,
    path: String,
    processes: Vec<u32>,
    windows: Vec<Window>,
}

impl Group {
    fn name(&self) -> String {
        let stem = || Path::new(&self.file).file_stem().map(|stem| stem.to_string_lossy().into());
        description(&self.path).or_else(stem).unwrap_or_else(|| self.file.clone())
    }

    /// Roomwright itself, and what Windows needs. A program that comes with Windows
    /// but has a window, such as a calculator, is like any other.
    fn is_essential(&self) -> bool {
        let own = std::env::current_exe().ok().and_then(|own| Some(own.parent()?.to_owned()));
        own.is_some_and(|folder| is_inside(&self.path, &folder))
            || self.windows.is_empty() && is_inside(&self.path, &folders::windows())
    }

    /// How many copies are still there. A program may close its window and go on
    /// without one, which is no concern of anyone who didn't force it.
    fn count(&self, all: bool) -> u32 {
        let count = if all {
            self.processes.len()
        } else {
            self.windows.iter().map(|window| window.process).collect::<BTreeSet<_>>().len()
        };
        count.try_into().unwrap_or(u32::MAX)
    }

    fn describe(self) -> RunningProgram {
        RunningProgram {
            name: self.name(),
            essential: self.is_essential(),
            memory_kb: self.processes.iter().map(|process| memory_kb(*process)).sum(),
            windows: self
                .windows
                .into_iter()
                .take(MOST_TITLES)
                .map(|window| window.title)
                .collect(),
            file: self.file,
        }
    }
}

/// Everything in this session that can be looked at, by the name of its file. What
/// can't be looked at belongs to Windows.
fn look() -> Result<BTreeMap<String, Group>, WinError> {
    let mut groups = BTreeMap::new();
    let mut keys = HashMap::new();
    for (process, file) in processes()? {
        let Some(path) = process_path(process) else { continue };
        let key = file.to_lowercase();
        keys.insert(process, key.clone());
        let new = || Group { file, path, processes: Vec::new(), windows: Vec::new() };
        groups.entry(key).or_insert_with(new).processes.push(process);
    }
    for window in windows()? {
        if let Some(group) = keys.get(&window.process).and_then(|key| groups.get_mut(key)) {
            group.windows.push(window);
        }
    }
    Ok(groups)
}

/// The number and file of every process in this session.
pub(crate) fn processes() -> Result<Vec<(u32, String)>, WinError> {
    let session_of = |process| {
        let mut session = 0;
        // SAFETY: `session` outlives the call.
        unsafe { ProcessIdToSessionId(process, &mut session) }.is_ok().then_some(session)
    };
    // SAFETY: takes no arguments.
    let here = session_of(unsafe { GetCurrentProcessId() });
    let mut found = all_processes()?;
    found.retain(|(process, _)| session_of(*process) == here);
    Ok(found)
}

/// The same for all of this PC.
pub(crate) fn all_processes() -> Result<Vec<(u32, String)>, WinError> {
    let mut found = Vec::new();
    let mut entry =
        PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    // SAFETY: the snapshot is owned right away, and `entry` has the size it claims.
    unsafe {
        let snapshot =
            CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).doing("listing the programs")?;
        let snapshot = OwnedHandle::from_raw_handle(snapshot.0);
        let list = HANDLE(snapshot.as_raw_handle());
        let mut more = Process32FirstW(list, &mut entry);
        while more.is_ok() {
            // The first two aren't programs.
            if entry.th32ProcessID > 4 {
                found.push((entry.th32ProcessID, until_zero(&entry.szExeFile)));
            }
            more = Process32NextW(list, &mut entry);
        }
    }
    Ok(found)
}

/// Ends a process at once. One that has gone by itself is no mistake.
pub(crate) fn end(process: u32) -> windows::core::Result<()> {
    // SAFETY: the handle is owned right away.
    unsafe {
        let handle = match OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, process) {
            Err(error) if error.code() != E_ACCESSDENIED => return Ok(()),
            opened => OwnedHandle::from_raw_handle(opened?.0),
        };
        let handle = HANDLE(handle.as_raw_handle());
        // As long as others still ask about one that has gone, Windows refuses to end
        // it again.
        if WaitForSingleObject(handle, 0) == WAIT_OBJECT_0 {
            return Ok(());
        }
        TerminateProcess(handle, 1)
    }
}

/// A window that people would call one: Alt+Tab offers it.
pub(crate) struct Window {
    pub(crate) handle: HWND,
    /// Whose window it is. For a Store app that isn't the one that Windows says.
    pub(crate) process: u32,
    pub(crate) title: String,
}

impl Window {
    fn new(handle: HWND) -> Option<Self> {
        let class = class(handle);
        if NOT_FOR_PEOPLE.contains(&class.as_str()) || !is_in_the_taskbar(handle) {
            return None;
        }
        // An empty frame waits for an app that isn't there yet, or has gone.
        let process = if class == FRAME { inner_process(handle)? } else { process_of(handle) };
        let mut title = [0; LONGEST_TITLE + 1];
        // SAFETY: Windows checks the handle and knows the length of the buffer. It
        // keeps the title itself, so a program that hangs can't hold this up.
        let length = unsafe { GetWindowTextW(handle, &mut title) };
        let title = String::from_utf16_lossy(&title[..usize::try_from(length).ok()?]);
        let title = title.trim().to_owned();
        (!title.is_empty()).then_some(Self { handle, process, title })
    }

    fn ask_to_close(&self) -> windows::core::Result<()> {
        // SAFETY: Windows checks the handle. This only leaves a message.
        match unsafe { PostMessageW(Some(self.handle), WM_CLOSE, WPARAM(0), LPARAM(0)) } {
            // It closed by itself in the meantime.
            Err(error) if error.code() != E_ACCESSDENIED => Ok(()),
            asked => asked,
        }
    }
}

/// All windows of this desktop, the front one first.
pub(crate) fn windows() -> Result<Vec<Window>, WinError> {
    unsafe extern "system" fn visit(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the pointer passed to EnumWindows below, which returns
        // before the list goes away.
        unsafe { &mut *(found.0 as *mut Vec<Window>) }.extend(Window::new(window));
        true.into()
    }
    let mut found = Vec::new();
    // SAFETY: the callback only uses `found` during this call.
    unsafe { EnumWindows(Some(visit), LPARAM(&raw mut found as isize)) }
        .doing("listing the windows")?;
    Ok(found)
}

/// Whether the taskbar has a button for it, on this virtual desktop or another one.
fn is_in_the_taskbar(window: HWND) -> bool {
    // SAFETY: Windows checks the handle, and `cloaked` has the size that is passed.
    unsafe {
        let style = WINDOW_EX_STYLE(GetWindowLongPtrW(window, GWL_EXSTYLE) as u32);
        let is_aside = style.contains(WS_EX_TOOLWINDOW) || GetWindow(window, GW_OWNER).is_ok();
        if !IsWindowVisible(window).as_bool() || is_aside && !style.contains(WS_EX_APPWINDOW) {
            return false;
        }
        let mut cloaked = 0u32;
        let size = size_of_val(&cloaked) as u32;
        let known = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size);
        // Windows hides what is on another virtual desktop. Programs hide what
        // isn't meant to be seen.
        known.is_err() || cloaked & !DWM_CLOAKED_SHELL == 0
    }
}

fn class(window: HWND) -> String {
    let mut class = [0; 64];
    // SAFETY: Windows checks the handle and knows the length of the buffer.
    let length = unsafe { GetClassNameW(window, &mut class) };
    String::from_utf16_lossy(&class[..usize::try_from(length).unwrap_or(0)])
}

/// What a process keeps in memory for itself alone, as Task Manager counts it.
fn memory_kb(process: u32) -> u64 {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX2::default();
    // SAFETY: the handle is owned right away. The short record is the start of the
    // long one, and the size says which of them is meant.
    let bytes = unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process) else {
            return 0;
        };
        let handle = OwnedHandle::from_raw_handle(handle.0);
        let mut ask = |size: usize| {
            let counters = (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>();
            GetProcessMemoryInfo(HANDLE(handle.as_raw_handle()), counters, size as u32).is_ok()
        };
        if ask(size_of::<PROCESS_MEMORY_COUNTERS_EX2>()) {
            counters.PrivateWorkingSetSize
        } else if ask(size_of::<PROCESS_MEMORY_COUNTERS>()) {
            // Before 2023, Windows didn't know that number.
            counters.WorkingSetSize
        } else {
            0
        }
    };
    bytes as u64 / 1024
}

/// Windows doesn't tell capital letters apart, so paths can't be compared directly.
fn is_inside(path: &str, folder: &Path) -> bool {
    let folder = folder.to_string_lossy().trim_end_matches('\\').to_lowercase();
    let rest = path.to_lowercase().strip_prefix(&folder).map(str::to_owned);
    !folder.is_empty() && rest.is_some_and(|rest| rest.starts_with('\\'))
}

fn until_zero(text: &[u16]) -> String {
    let end = text.iter().position(|letter| *letter == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}

#[cfg(test)]
mod tests {
    use std::{
        process::{Child, Command},
        sync::atomic::{AtomicU32, Ordering},
    };

    use windows::{
        Win32::{
            Foundation::{LRESULT, WPARAM},
            UI::WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE,
                PeekMessageW, PostQuitMessage, RegisterClassW, WINDOW_STYLE, WM_DESTROY, WM_QUIT,
                WNDCLASSW, WS_CAPTION, WS_EX_NOACTIVATE, WS_VISIBLE,
            },
        },
        core::PCWSTR,
    };

    use super::*;
    use crate::wide;

    const ROLE: &str = "ROOMWRIGHT_TEST_ROLE";
    const TITLE: &str = "Star Hopper – level 3";

    /// A copy of this test program under another name, playing one of the roles of
    /// `another_program`. It ends with this.
    struct Player {
        process: Child,
        file: String,
        _folder: tempfile::TempDir,
    }

    impl Player {
        fn start(role: &str) -> Self {
            // Each has a name of its own, because programs are counted by their names.
            static NEXT: AtomicU32 = AtomicU32::new(1);
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let folder = tempfile::tempdir().unwrap();
            let file = format!("RW-test-{role}-{}-{number}.exe", std::process::id());
            let program = folder.path().join(&file);
            std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
            let process = Command::new(program)
                .args(["--ignored", "--exact", "running::tests::another_program"])
                .env(ROLE, role)
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            Self { process, file, _folder: folder }
        }

        /// Waits until it runs, with a window or without.
        fn running(&self, with_window: bool) -> RunningProgram {
            for _ in 0..200 {
                let found =
                    programs().unwrap().into_iter().find(|program| program.file == self.file);
                if let Some(found) = found
                    && found.windows.is_empty() != with_window
                {
                    return found;
                }
                thread::sleep(LOOK_AGAIN);
            }
            panic!("{} doesn't show up", self.file);
        }
    }

    impl Drop for Player {
        fn drop(&mut self) {
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
    }

    /// Plays its role in a process of its own. Its window lies far outside every
    /// monitor and takes neither the keyboard nor a place in the taskbar.
    #[test]
    #[ignore = "started by the other tests"]
    fn another_program() {
        unsafe extern "system" fn stubborn(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            // SAFETY: passes on what Windows handed over.
            if m == WM_CLOSE { LRESULT(0) } else { unsafe { polite(w, m, wp, lp) } }
        }
        unsafe extern "system" fn polite(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            // SAFETY: as above.
            unsafe {
                if m == WM_DESTROY {
                    PostQuitMessage(0);
                }
                DefWindowProcW(w, m, wp, lp)
            }
        }
        let Ok(role) = std::env::var(ROLE) else { return };
        let until = Instant::now() + Duration::from_secs(20);
        if role == "hidden" {
            thread::sleep(Duration::from_secs(20));
            return;
        }
        let answer = if role == "stubborn" { stubborn } else { polite };
        let (class, title) = (wide("Roomwright test program"), wide(TITLE));
        let (class, title) = (PCWSTR(class.as_ptr()), PCWSTR(title.as_ptr()));
        // SAFETY: both texts outlive the window, which belongs to this thread.
        unsafe {
            let kind =
                WNDCLASSW { lpfnWndProc: Some(answer), lpszClassName: class, ..Default::default() };
            RegisterClassW(&kind);
            let style = WINDOW_STYLE(WS_CAPTION.0 | WS_VISIBLE.0);
            let (x, y, wide, high) = (-20_000, -20_000, 300, 200);
            let extra = WS_EX_NOACTIVATE;
            let window = CreateWindowExW(
                extra, class, title, style, x, y, wide, high, None, None, None, None,
            )
            .unwrap();
            let mut message = MSG::default();
            while Instant::now() < until {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    if message.message == WM_QUIT {
                        return;
                    }
                    DispatchMessageW(&message);
                }
                thread::sleep(Duration::from_millis(5));
            }
            let _ = DestroyWindow(window);
        }
    }

    #[test]
    fn a_program_with_a_window_is_found_and_closes_when_asked() {
        let mut player = Player::start("polite");
        let running = player.running(true);
        assert_eq!(running.windows, [TITLE]);
        assert!(!running.essential && running.memory_kb > 100, "{} KB", running.memory_kb);
        // Capital letters make no difference to Windows.
        let closing = close(&player.file.to_uppercase(), false).unwrap();
        assert_eq!(closing.left, 0);
        assert!(player.process.wait().unwrap().success());
        assert!(matches!(close(&player.file, false), Err(CloseError::NotRunning(_))));
    }

    #[test]
    fn a_program_that_asks_first_stays_until_it_is_forced() {
        let player = Player::start("stubborn");
        player.running(true);
        let moment = Duration::from_millis(200);
        assert_eq!(close_within(moment, &player.file, false).unwrap().left, 1);
        assert_eq!(close(&player.file, true).unwrap().left, 0);
    }

    #[test]
    fn a_program_without_a_window_only_ends_by_force() {
        let player = Player::start("hidden");
        assert!(!player.running(false).essential);
        let refused = close(&player.file, false).unwrap_err();
        assert!(matches!(refused, CloseError::NoWindow(_)), "{refused}");
        assert_eq!(close(&player.file, true).unwrap().left, 0);
    }

    #[test]
    fn each_copy_is_known_with_its_start_and_can_be_ended() {
        let before = SystemTime::now() - Duration::from_secs(2);
        let mut player = Player::start("stubborn");
        player.running(true);
        let mut watcher = WindowWatcher::default();
        let mut find = || {
            let mut programs = watcher.programs().unwrap().into_iter();
            programs.find(|program| program.file == player.file)
        };
        let program = find().unwrap();
        assert_eq!(program.process, player.process.id());
        assert!(program.started > before && program.started <= SystemTime::now());
        assert!(program.path.ends_with(&program.file) && program.product.is_none());
        // Without a name of its own, it goes by that of its file.
        assert_eq!(format!("{}.exe", program.name), program.file);
        assert_eq!(find().unwrap(), program);

        end_copy(program.process, false).unwrap();
        thread::sleep(Duration::from_millis(100));
        assert!(find().is_some(), "it doesn't end when asked");
        end_copy(program.process, true).unwrap();
        player.process.wait().unwrap();
        assert_eq!(find(), None);
        // One that has gone is no mistake.
        end_copy(program.process, true).unwrap();
        end_copy(program.process, false).unwrap();
    }

    #[test]
    fn roomwright_and_windows_are_left_alone() {
        let own = std::env::current_exe().unwrap();
        let own = own.file_name().unwrap().to_string_lossy();
        let refused = close(&own, true).unwrap_err();
        assert!(matches!(refused, CloseError::Essential(_)), "{refused}");
        let missing = close("roomwright-has-no-such.exe", true).unwrap_err();
        assert!(matches!(missing, CloseError::NotRunning(_)), "{missing}");
        // The programs that every Windows session needs have no windows.
        let programs = programs().unwrap();
        let essential = programs.iter().filter(|program| program.essential);
        assert!(essential.count() > 2);
        assert!(!programs.iter().any(|program| program.name.is_empty()));
    }

    #[test]
    fn folders_are_compared_as_windows_does() {
        let windows = Path::new(r"C:\Windows\");
        assert!(is_inside(r"c:\WINDOWS\system32\svchost.exe", windows));
        assert!(!is_inside(r"C:\Windows.old\notepad.exe", windows));
        assert!(!is_inside(r"C:\Games\hopper.exe", Path::new("")));
    }
}
