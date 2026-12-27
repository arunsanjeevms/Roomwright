//! Decides whether Windows may be showing a sign-in screen or an administrator
//! prompt.
//!
//! It asks about the desktop this program is already on, the session, and the
//! window in front. Nothing here opens another desktop or switches to one, and
//! nothing elsewhere in this crate may either.

use windows::{
    Win32::{
        Foundation::{HANDLE, HWND},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            RemoteDesktop::{
                WTS_CURRENT_SESSION, WTS_SESSIONSTATE_UNLOCK, WTSFreeMemory, WTSINFOEXW,
                WTSQuerySessionInformationW, WTSSessionInfoEx,
            },
            StationsAndDesktops::{
                GetThreadDesktop, GetUserObjectInformationW, HDESK, UOI_IO, UOI_NAME,
                USER_OBJECT_INFORMATION_INDEX,
            },
            SystemInformation::GetSystemDirectoryW,
            Threading::{
                GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
        UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, IsWindowVisible},
    },
    core::{BOOL, Owned, PWSTR, Result},
};

/// The desktop that programs run on. Sign-in and prompts have their own.
const ORDINARY_DESKTOP: &str = "Default";
const PROMPT_PROGRAM: &str = "consent.exe";
const LONGEST_PATH: usize = 1024;

#[derive(Default)]
pub struct Guard {
    /// The window last seen in front. Looking up its program again and again
    /// would be slow.
    front: Option<Window>,
    prompt: Option<Window>,
}

impl Guard {
    /// Any doubt counts as a yes.
    pub fn is_protected(&mut self) -> bool {
        !is_ordinary_desktop_in_use() || is_session_locked() || self.is_prompt_open()
    }

    /// A policy can move administrator prompts onto the ordinary desktop, where
    /// they are windows like any other.
    fn is_prompt_open(&mut self) -> bool {
        if self.prompt.is_some_and(Window::is_open) {
            return true;
        }
        let front = Window::in_front();
        if front != self.front {
            self.front = front;
            self.prompt = front.filter(|window| is_administrator_prompt(window.process));
            return self.prompt.is_some();
        }
        self.prompt = None;
        false
    }
}

/// While Windows shows a desktop of its own, the ordinary one gets no input.
fn is_ordinary_desktop_in_use() -> bool {
    // SAFETY: the calls take no pointers. The handle belongs to the thread, and
    // must not be closed.
    let Ok(desktop) = (unsafe { GetThreadDesktop(GetCurrentThreadId()) }) else {
        return false;
    };
    gets_input(desktop)
        && desktop_name(desktop).is_ok_and(|name| name.eq_ignore_ascii_case(ORDINARY_DESKTOP))
}

fn gets_input(desktop: HDESK) -> bool {
    let mut answer = [BOOL(0)];
    describe_desktop(desktop, UOI_IO, &mut answer).is_ok() && answer[0].as_bool()
}

fn desktop_name(desktop: HDESK) -> Result<String> {
    let mut name = [0u16; 64];
    describe_desktop(desktop, UOI_NAME, &mut name)?;
    Ok(super::text(&name))
}

fn describe_desktop<T: Copy>(
    desktop: HDESK,
    what: USER_OBJECT_INFORMATION_INDEX,
    answer: &mut [T],
) -> Result<()> {
    let size = size_of_val(answer) as u32;
    let answer = Some(answer.as_mut_ptr().cast());
    // SAFETY: `answer` points to `size` writable bytes. Both kinds of answer used
    // here are plain numbers, for which any bytes are valid.
    unsafe { GetUserObjectInformationW(HANDLE(desktop.0), what, answer, size, None) }
}

/// The picture and clock of the lock screen can be on the ordinary desktop, so
/// only the session tells that it is locked.
fn is_session_locked() -> bool {
    session_flags() != Some(WTS_SESSIONSTATE_UNLOCK)
}

fn session_flags() -> Option<u32> {
    let mut answer = PWSTR::null();
    let mut size = 0;
    // SAFETY: both pointers are valid. On success, `answer` points to `size` bytes
    // that have to be freed.
    unsafe {
        WTSQuerySessionInformationW(
            None,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut answer,
            &mut size,
        )
        .ok()?;
    }
    let is_complete = size as usize >= size_of::<WTSINFOEXW>();
    // SAFETY: the answer to this question has this type, and is long enough.
    let info = is_complete.then(|| unsafe { answer.0.cast::<WTSINFOEXW>().read_unaligned() });
    // SAFETY: the memory came from the call above and isn't used again.
    unsafe { WTSFreeMemory(answer.0.cast()) };
    let info = info.filter(|info| info.Level == 1)?;
    // SAFETY: level 1 is the only kind of data, and the level says it is there.
    Some(unsafe { info.Data.WTSInfoExLevel1.SessionFlags } as u32)
}

/// A window and the process it belongs to. The process is part of it because
/// Windows gives the numbers of closed windows to new ones.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Window {
    handle: isize,
    process: u32,
}

impl Window {
    fn in_front() -> Option<Self> {
        // SAFETY: the call takes no arguments.
        Self::identify(unsafe { GetForegroundWindow() })
    }

    fn identify(window: HWND) -> Option<Self> {
        let mut process = 0;
        // SAFETY: `process` is writable. Handles of closed windows are allowed.
        let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        (thread != 0).then_some(Self { handle: window.0 as isize, process })
    }

    fn is_open(self) -> bool {
        let window = HWND(self.handle as _);
        // SAFETY: handles of closed windows are allowed.
        Self::identify(window) == Some(self) && unsafe { IsWindowVisible(window) }.as_bool()
    }
}

/// Whether a process is the prompt that comes with Windows. A student's program of
/// the same name isn't, or it could be used to hide the screen.
fn is_administrator_prompt(process: u32) -> bool {
    match program_path(process) {
        Ok(path) => prompt_path().is_some_and(|prompt| path.eq_ignore_ascii_case(&prompt)),
        // The real one refuses to answer ordinary users.
        Err(_) => program_name(process)
            .is_ok_and(|name| name.is_some_and(|name| name.eq_ignore_ascii_case(PROMPT_PROGRAM))),
    }
}

fn prompt_path() -> Option<String> {
    let mut folder = [0; LONGEST_PATH];
    // SAFETY: the buffer is writable for as long as the call takes.
    let length = unsafe { GetSystemDirectoryW(Some(&mut folder)) } as usize;
    (1..LONGEST_PATH)
        .contains(&length)
        .then(|| format!(r"{}\{PROMPT_PROGRAM}", String::from_utf16_lossy(&folder[..length])))
}

fn program_path(process: u32) -> Result<String> {
    let mut path = [0u16; LONGEST_PATH];
    let mut length = LONGEST_PATH as u32;
    // SAFETY: a new handle is owned from the start. The buffer has `length` places,
    // and Windows changes that to how many it used.
    unsafe {
        let process = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process)?);
        let path = PWSTR(path.as_mut_ptr());
        QueryFullProcessImageNameW(*process, PROCESS_NAME_WIN32, path, &mut length)?;
    }
    Ok(super::text(&path[..length as usize]))
}

/// Looks a process up in the list of all, which needs no rights to the process.
fn program_name(process: u32) -> Result<Option<String>> {
    let size = size_of::<PROCESSENTRY32W>() as u32;
    let mut entry = PROCESSENTRY32W { dwSize: size, ..Default::default() };
    // SAFETY: a new handle is owned from the start, and `dwSize` tells Windows how
    // long the entry is.
    unsafe {
        let list = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut found = Process32FirstW(*list, &mut entry);
        while found.is_ok() {
            if entry.th32ProcessID == process {
                return Ok(Some(super::text(&entry.szExeFile)));
            }
            found = Process32NextW(*list, &mut entry);
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use windows::{
        Win32::System::StationsAndDesktops::{
            CreateDesktopW, DESKTOP_CONTROL_FLAGS, DESKTOP_CREATEWINDOW, DESKTOP_READOBJECTS,
        },
        core::w,
    };

    use super::*;

    /// This stands in for the real thing, because a test can't lock the PC: a
    /// desktop that isn't being shown must count as out of use.
    #[test]
    fn a_desktop_that_is_not_shown_gets_no_input() {
        // Creating a desktop fails without the right to create windows on it.
        let access = DESKTOP_READOBJECTS.0 | DESKTOP_CREATEWINDOW.0;
        // SAFETY: the name is a constant. The desktop is new, so it is ours to
        // close, and it is never shown.
        let hidden = unsafe {
            let flags = DESKTOP_CONTROL_FLAGS::default();
            CreateDesktopW(w!("RoomwrightTest"), None, None, flags, access, None)
                .map(|desktop| Owned::new(desktop))
        };
        let hidden = hidden.expect("a new desktop");
        assert!(!gets_input(*hidden));
        assert_eq!(desktop_name(*hidden).unwrap(), "RoomwrightTest");
    }

    #[test]
    fn a_broken_desktop_handle_counts_as_out_of_use() {
        assert!(!gets_input(HDESK::default()));
        assert!(desktop_name(HDESK::default()).is_err());
    }

    #[test]
    fn programs_are_told_apart_by_name_and_place() {
        let own = std::process::id();
        let path = program_path(own).unwrap();
        let name = program_name(own).unwrap().unwrap();
        assert!(path.ends_with(&name), "{path} should end with {name}");
        assert!(!is_administrator_prompt(own));
        assert!(program_path(0).is_err() && !is_administrator_prompt(0));
        assert!(prompt_path().unwrap().to_lowercase().ends_with(r"\system32\consent.exe"));
    }

    #[test]
    fn closed_windows_are_not_open() {
        assert!(Window::identify(HWND::default()).is_none());
        assert!(!Window { handle: 0, process: 0 }.is_open());
        assert!(!Window { handle: -1, process: std::process::id() }.is_open());
    }

    #[test]
    fn the_answer_is_the_same_on_every_thread() {
        let here = is_ordinary_desktop_in_use();
        let there = std::thread::spawn(is_ordinary_desktop_in_use).join().unwrap();
        assert_eq!(here, there);
        assert!(session_flags().is_some(), "the session should know its state");
    }
}
