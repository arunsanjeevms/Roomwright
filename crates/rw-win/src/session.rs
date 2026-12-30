//! Finds out who is signed in and starts programs in their session.

use std::{
    ffi::{OsStr, c_void},
    fs::File,
    marker::PhantomData,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
};

use windows::{
    Win32::{
        Foundation::{
            ERROR_OLD_WIN_VERSION, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0,
        },
        Security::SECURITY_ATTRIBUTES,
        Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType},
        System::{
            Console::{GetStdHandle, HPCON, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle},
            Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock},
            Pipes::CreatePipe,
            RemoteDesktop::{
                ProcessIdToSessionId, WTSActive, WTSEnumerateSessionsW, WTSFreeMemory,
                WTSGetActiveConsoleSessionId, WTSQuerySessionInformationW, WTSQueryUserToken,
                WTSUserName,
            },
            SystemInformation::{
                OSVERSIONINFOEXW, VER_SUITENAME, VerSetConditionMask, VerifyVersionInfoW,
            },
            Threading::{
                CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, CreateProcessW,
                DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, INFINITE,
                InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess,
                UpdateProcThreadAttribute, WaitForSingleObject,
            },
        },
    },
    core::{PCWSTR, PWSTR},
};

use crate::{Doing, WinError, accounts::account_of, wide};

/// Windows has this for a server that lets in only a few administrators, and for every
/// PC that is made for one person.
const ONE_PERSON: u16 = 0x100;
/// Asks whether Windows has all of the given suites.
const HAS_ALL: u8 = 6;

/// The rights of a signed-in user. Only the service may ask for them.
pub struct UserToken(OwnedHandle);

impl UserToken {
    /// The number of their account, under which their settings are in the registry.
    pub fn account(&self) -> Result<String, WinError> {
        account_of(&self.0).doing("looking up who is signed in")
    }
}

/// The sessions that somebody is looking at right now, and then the one at the PC
/// itself, which may be waiting for somebody to sign in.
fn active() -> (Vec<u32>, u32) {
    let mut list = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: Windows fills `list` with `count` entries, which are copied before
    // the memory is given back.
    unsafe {
        let here = WTSGetActiveConsoleSessionId();
        if WTSEnumerateSessionsW(None, 0, 1, &mut list, &mut count).is_err() {
            return (Vec::new(), here);
        }
        let sessions = std::slice::from_raw_parts(list, count as usize);
        let active = sessions.iter().filter(|session| session.State == WTSActive);
        let active = active.map(|session| session.SessionId).collect();
        WTSFreeMemory(list.cast());
        (active, here)
    }
}

/// The session that someone is using right now: the one at the PC itself if
/// there is one, or else one over Remote Desktop. `None` at the sign-in screen.
pub fn in_use() -> Option<u32> {
    let (active, here) = active();
    active.iter().find(|session| **session == here).or(active.first()).copied()
}

/// The session at the PC itself, if someone is using it.
pub fn at_the_pc() -> Option<u32> {
    let (active, here) = active();
    active.contains(&here).then_some(here)
}

/// The sessions that are in use over Remote Desktop.
pub fn from_elsewhere() -> Vec<u32> {
    let (mut active, here) = active();
    active.retain(|session| *session != here);
    active
}

pub fn is_active(session: u32) -> bool {
    active().0.contains(&session)
}

/// Which session a program runs in. `None` once it has ended.
pub fn of_process(process: u32) -> Option<u32> {
    let mut session = 0;
    // SAFETY: Windows writes the number there.
    unsafe { ProcessIdToSessionId(process, &mut session) }.ok()?;
    Some(session)
}

/// The name with which somebody has signed in to a session.
pub fn user_name(session: u32) -> Option<String> {
    let mut name = PWSTR::null();
    let mut bytes = 0;
    // SAFETY: Windows hands out text that ends in a zero, which is copied before the
    // memory is given back.
    let name = unsafe {
        WTSQuerySessionInformationW(None, session, WTSUserName, &mut name, &mut bytes).ok()?;
        let copied = String::from_utf16_lossy(name.as_wide());
        WTSFreeMemory(name.0.cast());
        copied
    };
    (!name.is_empty()).then_some(name)
}

/// Whether this is a server that is there for many people to work on at the same time.
/// Any other lets one person in, or a few administrators.
pub fn is_for_many() -> bool {
    let mut version = OSVERSIONINFOEXW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOEXW>() as u32,
        wSuiteMask: ONE_PERSON,
        ..Default::default()
    };
    // SAFETY: Windows only reads `version`, and it knows its size.
    unsafe {
        let has_all = VerSetConditionMask(0, VER_SUITENAME, HAS_ALL);
        match VerifyVersionInfoW(&mut version, VER_SUITENAME, has_all) {
            Ok(()) => false,
            Err(error) => error.code() == ERROR_OLD_WIN_VERSION.to_hresult(),
        }
    }
}

/// Whoever is signed in to a session. `None` in a program that isn't allowed to
/// ask, and for a session that has just ended.
pub fn user_of(session: u32) -> Option<UserToken> {
    let mut token = HANDLE::default();
    // SAFETY: the token is owned by the value returned and closed with it.
    unsafe {
        WTSQueryUserToken(session, &mut token).ok()?;
        Some(UserToken(OwnedHandle::from_raw_handle(token.0)))
    }
}

/// The pipes that a program started with [`start`] was given, to read from and
/// to write to. Only the first call gets them.
pub fn inherited_pipes() -> Option<(File, File)> {
    let take = |which| {
        // SAFETY: the handle is this program's own. Taking it out of its place
        // first means that nothing else will use or close it.
        unsafe {
            let handle = GetStdHandle(which).ok().filter(|handle| !handle.is_invalid())?;
            let is_pipe = GetFileType(handle) == FILE_TYPE_PIPE;
            is_pipe.then(|| {
                let _ = SetStdHandle(which, HANDLE::default());
                File::from(OwnedHandle::from_raw_handle(handle.0))
            })
        }
    };
    Some((take(STD_INPUT_HANDLE)?, take(STD_OUTPUT_HANDLE)?))
}

/// A program started here, and the pipes to it. It ends when this is dropped.
pub struct Child {
    process: OwnedHandle,
    /// What the program writes.
    pub output: Option<File>,
    /// What the program reads.
    pub input: Option<File>,
}

impl Child {
    /// Waits until the program has ended.
    pub fn wait(&self) {
        // SAFETY: the handle is open for as long as `self` is.
        unsafe { WaitForSingleObject(HANDLE(self.process.as_raw_handle()), INFINITE) };
    }

    pub fn is_running(&self) -> bool {
        // SAFETY: as above.
        unsafe { WaitForSingleObject(HANDLE(self.process.as_raw_handle()), 0) != WAIT_OBJECT_0 }
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        // Hanging up lets the program finish by itself, which it does at once.
        (self.input, self.output) = (None, None);
        // SAFETY: the handle is open for as long as `self` is.
        unsafe {
            let process = HANDLE(self.process.as_raw_handle());
            if WaitForSingleObject(process, 2000) != WAIT_OBJECT_0 {
                let _ = TerminateProcess(process, 1);
            }
        }
    }
}

/// Starts a program with pipes for its input and output. With a token it runs
/// as that user on their desktop, otherwise as this program's own user.
pub fn start(
    program: &Path,
    arguments: &[&str],
    user: Option<&UserToken>,
) -> Result<Child, WinError> {
    let (their_input, our_input) = pipe()?;
    let (our_output, their_output) = pipe()?;
    // Only these two are passed on, and nothing else this program has open.
    let passed_on = [HANDLE(their_input.as_raw_handle()), HANDLE(their_output.as_raw_handle())];
    for handle in passed_on {
        // SAFETY: both handles are open.
        unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT) }
            .doing("preparing the pipes")?;
    }

    let attributes = Attributes::passing_on(&passed_on)?;
    let mut desktop = wide("winsta0\\default");
    let mut startup = STARTUPINFOEXW { lpAttributeList: attributes.list(), ..Default::default() };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.lpDesktop = PWSTR(desktop.as_mut_ptr());
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = passed_on[0];
    startup.StartupInfo.hStdOutput = passed_on[1];

    let file = wide(program);
    let mut line = command_line(program.as_os_str(), arguments);
    let how = EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT;
    let mut started = PROCESS_INFORMATION::default();
    // SAFETY: every pointer is to a value that outlives the call, and the texts
    // end in a zero. Both handles that come back are owned below.
    unsafe {
        let (file, line) = (PCWSTR(file.as_ptr()), Some(PWSTR(line.as_mut_ptr())));
        match user {
            None => CreateProcessW(
                file,
                line,
                None,
                None,
                true,
                how,
                None,
                PCWSTR::null(),
                &startup.StartupInfo,
                &mut started,
            ),
            Some(UserToken(token)) => {
                let token = HANDLE(token.as_raw_handle());
                let mut environment = std::ptr::null_mut();
                CreateEnvironmentBlock(&mut environment, Some(token), false)
                    .doing("reading the user's environment")?;
                let result = CreateProcessAsUserW(
                    Some(token),
                    file,
                    line,
                    None,
                    None,
                    true,
                    how,
                    Some(environment.cast_const()),
                    PCWSTR::null(),
                    &startup.StartupInfo,
                    &mut started,
                );
                let _ = DestroyEnvironmentBlock(environment);
                result
            }
        }
        .doing("starting a program")?;
        drop(OwnedHandle::from_raw_handle(started.hThread.0));
        Ok(Child {
            process: OwnedHandle::from_raw_handle(started.hProcess.0),
            output: Some(File::from(our_output)),
            input: Some(File::from(our_input)),
        })
    }
}

/// The end to read from, and the end to write to.
pub(crate) fn pipe() -> Result<(OwnedHandle, OwnedHandle), WinError> {
    let (mut from, mut to) = (HANDLE::default(), HANDLE::default());
    // SAFETY: both handles are owned right away.
    unsafe {
        CreatePipe(&mut from, &mut to, None::<*const SECURITY_ATTRIBUTES>, 256 * 1024)
            .doing("making a pipe")?;
        Ok((OwnedHandle::from_raw_handle(from.0), OwnedHandle::from_raw_handle(to.0)))
    }
}

/// Something special that a new program gets.
pub(crate) struct Attributes<'a> {
    buffer: Vec<usize>,
    _handles: PhantomData<&'a [HANDLE]>,
}

impl<'a> Attributes<'a> {
    /// It may use these handles, and no others.
    fn passing_on(handles: &'a [HANDLE]) -> Result<Self, WinError> {
        let which = PROC_THREAD_ATTRIBUTE_HANDLE_LIST;
        // SAFETY: the handles outlive the list.
        unsafe { Self::with(which, handles.as_ptr().cast(), size_of_val(handles)) }
    }

    /// It reads and writes there.
    pub(crate) fn in_console(console: HPCON) -> Result<Self, WinError> {
        let which = PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE;
        // SAFETY: here the value itself takes the place of a pointer to it.
        unsafe { Self::with(which, console.0 as *const c_void, size_of::<HPCON>()) }
    }

    /// # Safety
    ///
    /// Unless `which` wants something else, `value` points to this many bytes, and they
    /// stay there for as long as the list is used.
    unsafe fn with(which: u32, value: *const c_void, length: usize) -> Result<Self, WinError> {
        let mut size = 0;
        // SAFETY: the first call only asks for the size, and the buffer made from
        // it stays in place for as long as the list is used. The caller sees to the
        // value.
        unsafe {
            let _ = InitializeProcThreadAttributeList(None, 1, None, &mut size);
            let buffer = vec![0usize; size.div_ceil(size_of::<usize>())];
            let attributes = Self { buffer, _handles: PhantomData };
            InitializeProcThreadAttributeList(Some(attributes.list()), 1, None, &mut size)
                .doing("preparing to start a program")?;
            UpdateProcThreadAttribute(
                attributes.list(),
                0,
                which as usize,
                Some(value),
                length,
                None,
                None,
            )
            .doing("preparing to start a program")?;
            Ok(attributes)
        }
    }

    pub(crate) fn list(&self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        LPPROC_THREAD_ATTRIBUTE_LIST(self.buffer.as_ptr().cast_mut().cast())
    }
}

impl Drop for Attributes<'_> {
    fn drop(&mut self) {
        // SAFETY: the list was set up, or is all zeros, which this accepts.
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

/// Puts arguments on one line, so that the program reads back the same ones.
pub(crate) fn command_line(program: &OsStr, arguments: &[&str]) -> Vec<u16> {
    let mut line = format!("\"{}\"", program.to_string_lossy());
    for argument in arguments {
        line.push(' ');
        quote(argument, &mut line);
    }
    wide(line)
}

fn quote(argument: &str, line: &mut String) {
    let is_plain = |letter: char| !letter.is_whitespace() && letter != '"';
    if !argument.is_empty() && argument.chars().all(is_plain) {
        line.push_str(argument);
        return;
    }
    line.push('"');
    let mut slashes = 0;
    for letter in argument.chars() {
        // Before a quote, every backslash has to be doubled.
        let extra = if letter == '"' { slashes + 1 } else { 0 };
        line.extend(std::iter::repeat_n('\\', extra));
        line.push(letter);
        slashes = if letter == '\\' { slashes + 1 } else { 0 };
    }
    line.extend(std::iter::repeat_n('\\', slashes));
    line.push('"');
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use super::*;

    #[test]
    fn arguments_survive_the_command_line() {
        let quoted = |argument: &str| {
            let mut line = String::new();
            quote(argument, &mut line);
            line
        };
        assert_eq!(quoted("--practice"), "--practice");
        assert_eq!(quoted(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(quoted("say \"hi\""), r#""say \"hi\"""#);
        assert_eq!(quoted(""), "\"\"");
    }

    #[test]
    fn a_program_talks_through_its_pipes_and_ends_when_they_close() {
        let windows = std::env::var("SystemRoot").unwrap();
        let sort = Path::new(&windows).join("System32\\sort.exe");
        let mut child = start(&sort, &[], None).unwrap();
        assert!(child.is_running());
        let mut input = child.input.take().unwrap();
        input.write_all(b"pears\r\napples\r\n").unwrap();
        drop(input);
        let mut sorted = String::new();
        child.output.take().unwrap().read_to_string(&mut sorted).unwrap();
        assert_eq!(sorted, "apples\r\npears\r\n");
        child.wait();
        assert!(!child.is_running());
    }

    /// This looks at whatever PC it runs on, so it can only compare the answers.
    #[test]
    fn sessions_are_at_the_pc_or_elsewhere() {
        let own = of_process(std::process::id()).unwrap();
        assert_eq!(of_process(u32::MAX), None);
        let elsewhere = from_elsewhere();
        if let Some(here) = at_the_pc() {
            assert_eq!(in_use(), Some(here));
            assert!(!elsewhere.contains(&here) && is_active(here));
        }
        assert!(elsewhere.iter().all(|session| is_active(*session)));
        if is_active(own) {
            let name = std::env::var("USERNAME").unwrap();
            assert_eq!(user_name(own).map(|name| name.to_lowercase()), Some(name.to_lowercase()));
        }
        // The very last number stands for one's own session.
        assert_eq!(user_name(u32::MAX - 1), None);
        // Tests run on PCs that are made for one person.
        assert!(!is_for_many());
    }

    #[test]
    fn only_the_service_gets_a_users_rights() {
        // Whoever runs this test is signed in, but may not act for anyone.
        if let Some(session) = in_use() {
            assert!(user_of(session).is_none());
        }
        assert!(user_of(u32::MAX).is_none());
    }

    #[test]
    fn a_program_that_does_not_exist_is_an_error() {
        assert!(start(Path::new("C:\\nothing\\here.exe"), &[], None).is_err());
    }
}
