//! The pages that are open in the browsers of this session, and how to leave them.
//!
//! Browsers show their address bar to programs that help people who can't see it. Only
//! that bar is read here, and never the page itself.

use std::{
    collections::{HashMap, HashSet},
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::{
            Accessibility::{
                CUIAutomation8, IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationElement,
                IUIAutomationTreeWalker, UIA_AutomationIdPropertyId, UIA_ClassNamePropertyId,
                UIA_ControlTypePropertyId, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
                UIA_HasKeyboardFocusPropertyId, UIA_ValueValuePropertyId,
            },
            WindowsAndMessaging::{PostMessageW, WM_APPCOMMAND},
        },
    },
    core::BSTR,
};

use crate::{
    Doing, WinError,
    dialogs::Com,
    launch,
    running::{Window, windows},
    system::{process_of, process_path},
};

/// Browsers by the name of their file, and what their windows are called at the end.
const BROWSERS: [(&str, &str); 11] = [
    ("msedge.exe", "Edge"),
    ("chrome.exe", "Chrome"),
    ("firefox.exe", "Firefox"),
    ("brave.exe", "Brave"),
    ("vivaldi.exe", "Vivaldi"),
    ("opera.exe", "Opera"),
    ("chromium.exe", "Chromium"),
    ("librewolf.exe", "LibreWolf"),
    ("waterfox.exe", "Waterfox"),
    ("floorp.exe", "Floorp"),
    ("zen.exe", "Zen Browser"),
];
/// How address bars call themselves: the end of the class in Chromium and whatever is
/// made from it, and the name in Firefox.
const CHROMIUM_BAR: &str = "OmniboxViewViews";
const FIREFOX_BAR: &str = "urlbar-input";

/// A browser that doesn't answer must not hold anything up.
const ANSWER_LIMIT_MS: u32 = 1_000;
const SEARCH_LIMIT: Duration = Duration::from_secs(2);
/// The bar is one of the first things in a window. After these many, there is none.
const MOST_PARTS: usize = 400;
/// Some windows have no address bar, or only later.
const SEARCH_AGAIN: Duration = Duration::from_secs(5);
/// How long a browser gets to close a tab before the next one is opened.
const CLOSING: Duration = Duration::from_secs(1);
/// The command that closes a tab, on keyboards that have such a key.
const APPCOMMAND_CLOSE: isize = 31;

/// The page in front of a browser window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub window: u64,
    /// As the browser shows it, often without its beginning. `None` if there is no
    /// address bar, or while someone is typing in it.
    pub address: Option<String>,
    /// Without the name of the browser.
    pub title: String,
}

/// Reads browser windows. It stays on the thread that made it.
pub struct Browsers {
    automation: IUIAutomation2,
    walker: IUIAutomationTreeWalker,
    /// What each part of a window has to tell about itself.
    wanted: IUIAutomationCacheRequest,
    /// How the browser behind a process is called, or `None` if it isn't one.
    names: HashMap<u32, Option<&'static str>>,
    seen: HashMap<u64, Seen>,
    _com: Com,
}

/// What is known about a window from before.
#[derive(Default)]
struct Seen {
    bar: Option<IUIAutomationElement>,
    /// When the bar was searched in vain.
    missed: Option<Instant>,
    title: String,
    address: Option<String>,
}

/// What stands in an address bar.
struct Bar {
    text: String,
    is_in_use: bool,
}

impl Browsers {
    pub fn new() -> Result<Self, WinError> {
        let com = Com::start_shared()?;
        let start = || -> windows::core::Result<_> {
            // SAFETY: COM is running on this thread for as long as `com` is held.
            unsafe {
                let automation: IUIAutomation2 =
                    CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
                automation.SetAutoSetFocus(false)?;
                automation.SetConnectionTimeout(ANSWER_LIMIT_MS)?;
                automation.SetTransactionTimeout(ANSWER_LIMIT_MS)?;
                let wanted = automation.CreateCacheRequest()?;
                for property in [
                    UIA_ControlTypePropertyId,
                    UIA_ClassNamePropertyId,
                    UIA_AutomationIdPropertyId,
                    UIA_HasKeyboardFocusPropertyId,
                    UIA_ValueValuePropertyId,
                ] {
                    wanted.AddProperty(property)?;
                }
                Ok((automation.ControlViewWalker()?, automation, wanted))
            }
        };
        let (walker, automation, wanted) = start().doing("getting ready to read address bars")?;
        let (names, seen) = (HashMap::new(), HashMap::new());
        Ok(Self { automation, walker, wanted, names, seen, _com: com })
    }

    /// The page in front of every browser window in this session.
    pub fn pages(&mut self) -> Result<Vec<Page>, WinError> {
        self.pages_of(|_| true)
    }

    fn pages_of(&mut self, is_wanted: impl Fn(u32) -> bool) -> Result<Vec<Page>, WinError> {
        let mut pages = Vec::new();
        let mut processes = HashSet::new();
        for Window { handle, process, title } in windows()? {
            if !is_wanted(process) {
                continue;
            }
            processes.insert(process);
            let find = || process_path(process).as_deref().and_then(browser_in);
            if let Some(browser) = *self.names.entry(process).or_insert_with(find) {
                pages.push(self.look_at(handle, page_title(&title, browser)));
            }
        }
        self.names.retain(|process, _| processes.contains(process));
        self.seen.retain(|window, _| pages.iter().any(|page| page.window == *window));
        Ok(pages)
    }

    fn look_at(&mut self, window: HWND, title: &str) -> Page {
        let key = window.0 as u64;
        let mut seen = self.seen.remove(&key).unwrap_or_default();
        let address = match self.read_bar(window, &mut seen) {
            Some(Bar { text, is_in_use: false }) => Some(text),
            // What someone is typing isn't the address of this page yet. As long as
            // the page is the same, so is its address.
            _ => seen.address.take().filter(|_| seen.title == title),
        };
        title.clone_into(&mut seen.title);
        seen.address.clone_from(&address);
        self.seen.insert(key, seen);
        Page { window: key, address, title: title.to_owned() }
    }

    fn read_bar(&self, window: HWND, seen: &mut Seen) -> Option<Bar> {
        if let Some(bar) = seen.bar.take() {
            // SAFETY: COM is running on this thread.
            if let Ok(bar) = unsafe { bar.BuildUpdatedCache(&self.wanted) } {
                let read = read(&bar);
                seen.bar = Some(bar);
                return Some(read);
            }
        }
        if seen.missed.is_some_and(|at| at.elapsed() < SEARCH_AGAIN) {
            return None;
        }
        seen.bar = self.search(window);
        seen.missed = seen.bar.is_none().then(Instant::now);
        seen.bar.as_ref().map(read)
    }

    /// Looks through the parts of a window for its address bar, but not into the page.
    /// Browsers go to great lengths to describe a page to whoever asks about it.
    fn search(&self, window: HWND) -> Option<IUIAutomationElement> {
        let deadline = Instant::now() + SEARCH_LIMIT;
        // SAFETY: COM is running on this thread, and Windows checks the handle.
        unsafe {
            let window = self.automation.ElementFromHandleBuildCache(window, &self.wanted).ok()?;
            let mut next = vec![self.walker.GetFirstChildElementBuildCache(&window, &self.wanted)];
            let mut some_field = None;
            for _ in 0..MOST_PARTS {
                let Some(part) = next.pop() else { break };
                let Ok(part) = part else { continue };
                if Instant::now() > deadline {
                    break;
                }
                next.push(self.walker.GetNextSiblingElementBuildCache(&part, &self.wanted));
                let text = |text: windows::core::Result<BSTR>| {
                    text.map_or_else(|_| String::new(), |text| String::from_utf16_lossy(&text))
                };
                if text(part.CachedClassName()).ends_with(CHROMIUM_BAR)
                    || text(part.CachedAutomationId()) == FIREFOX_BAR
                {
                    return Some(part);
                }
                let kind = part.CachedControlType().unwrap_or_default();
                if kind == UIA_EditControlTypeId {
                    // Older ones don't say more than that it's a field.
                    some_field.get_or_insert(part);
                } else if kind != UIA_DocumentControlTypeId {
                    next.push(self.walker.GetFirstChildElementBuildCache(&part, &self.wanted));
                }
            }
            some_field
        }
    }
}

fn read(bar: &IUIAutomationElement) -> Bar {
    // SAFETY: COM is running on this thread. Both were asked for with the bar.
    unsafe {
        let text = bar.GetCachedPropertyValue(UIA_ValueValuePropertyId);
        let text = text.ok().and_then(|text| BSTR::try_from(&text).ok()).unwrap_or_default();
        let is_in_use = bar.CachedHasKeyboardFocus().is_ok_and(|focus| focus.as_bool());
        Bar { text: String::from_utf16_lossy(&text), is_in_use }
    }
}

/// How the browser with this file is called, if it is one.
fn browser_in(path: &str) -> Option<&'static str> {
    let file = path.rsplit('\\').next().unwrap_or(path);
    let known = BROWSERS.iter().find(|(known, _)| known.eq_ignore_ascii_case(file));
    known.map(|(_, name)| *name)
}

/// The title of a page from that of its window, which ends with the browser's name.
fn page_title<'a>(window: &'a str, browser: &str) -> &'a str {
    let end =
        [" - ", " \u{2013} ", " \u{2014} "].iter().filter_map(|dash| window.rfind(dash)).max();
    match end {
        Some(end) if window[end..].contains(browser) => window[..end].trim_end(),
        // An empty tab may have no title of its own.
        None if window.contains(browser) && window.split_whitespace().count() <= 2 => "",
        _ => window,
    }
}

/// Closes the tab in front of a browser window. If there is a page to open instead,
/// that comes in a new tab of the same browser. Only a full address on the web counts,
/// because browsers also take options in its place.
pub fn leave(window: u64, instead: Option<&str>) -> Result<(), String> {
    let handle = HWND(window as *mut _);
    let Some(browser) = process_path(process_of(handle)).filter(|path| browser_in(path).is_some())
    else {
        // It has gone in the meantime, or the number belongs to something else now.
        return Ok(());
    };
    let title = title_of(window);
    let command = LPARAM(APPCOMMAND_CLOSE << 16);
    // SAFETY: Windows checks the handle. This only leaves a message.
    unsafe { PostMessageW(Some(handle), WM_APPCOMMAND, WPARAM(window as usize), command) }
        .doing("asking the browser to close a tab")
        .map_err(|error| error.to_string())?;
    let is_web_page =
        |address: &&str| ["https://", "http://"].iter().any(|start| address.starts_with(start));
    let Some(address) = instead.filter(is_web_page) else { return Ok(()) };
    // Otherwise the new tab might be the one that is closed.
    let deadline = Instant::now() + CLOSING;
    while title.is_some() && title_of(window) == title && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(25));
    }
    launch::open(&browser, address).map_err(|error| error.to_string())
}

/// `None` if there is no such window any more.
fn title_of(window: u64) -> Option<String> {
    let mut windows = windows().ok()?.into_iter();
    windows.find(|open| open.handle.0 as u64 == window).map(|open| open.title)
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        path::PathBuf,
        process::{Child, Command, Stdio},
    };

    use windows::{
        Win32::{
            Foundation::HANDLE,
            System::{
                JobObjects::{
                    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, TerminateJobObject,
                },
                Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
            },
        },
        core::BOOL,
    };

    use super::*;

    #[test]
    fn titles_lose_the_name_of_the_browser() {
        for (window, browser, page) in [
            ("Rivers - Google Chrome", "Chrome", "Rivers"),
            ("A - B - Google Chrome", "Chrome", "A - B"),
            ("Rivers and 2 more pages - Microsoft\u{200B} Edge", "Edge", "Rivers and 2 more pages"),
            ("Rivers \u{2014} Mozilla Firefox", "Firefox", "Rivers"),
            ("Rivers \u{2014} Mozilla Firefox Private Browsing", "Firefox", "Rivers"),
            ("Mozilla Firefox", "Firefox", ""),
            ("Brave", "Brave", ""),
            // A page may be about a browser, and a window may have another title.
            ("Edge of the world - Atlas", "Edge", "Edge of the world - Atlas"),
            ("The edge of the Firefox forest", "Firefox", "The edge of the Firefox forest"),
        ] {
            assert_eq!(page_title(window, browser), page, "{window}");
        }
    }

    #[test]
    fn browsers_are_known_by_their_file() {
        assert_eq!(
            browser_in(r"C:\Program Files\Google\Chrome\Application\CHROME.EXE"),
            Some("Chrome")
        );
        assert_eq!(browser_in(r"C:\chrome.exe\notepad.exe"), None);
        // This program isn't one, so nothing happens to it.
        assert!(leave(0, None).is_ok());
    }

    /// A browser of our own, with a folder of its own. All of it ends with this.
    struct OwnBrowser {
        /// Holds every process that belongs to it.
        job: OwnedHandle,
        process: Child,
        folder: Option<tempfile::TempDir>,
    }

    impl Drop for OwnBrowser {
        fn drop(&mut self) {
            // SAFETY: the job is open, and only this browser is in it.
            unsafe { TerminateJobObject(HANDLE(self.job.as_raw_handle()), 1) }.unwrap();
            self.process.wait().unwrap();
            // The files are free once the last process has gone.
            let mut folder = self.folder.take().map(tempfile::TempDir::keep);
            for _ in 0..50 {
                folder = folder.filter(|folder| std::fs::remove_dir_all(folder).is_err());
                if folder.is_none() {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
            println!("a folder is left behind: {folder:?}");
        }
    }

    impl OwnBrowser {
        fn start(program: &PathBuf, pages: &[String]) -> Self {
            let folder = tempfile::tempdir().unwrap();
            let mut command = Command::new(program);
            if program.ends_with("firefox.exe") {
                command.args(["-no-remote", "-profile"]).arg(folder.path());
                std::fs::write(folder.path().join("user.js"), FIREFOX_SETTINGS).unwrap();
                command.args(pages.iter().flat_map(|page| ["-url", page.as_str()]));
            } else {
                let mut own = std::ffi::OsString::from("--user-data-dir=");
                own.push(folder.path());
                command.arg(own).args(CHROMIUM_SETTINGS);
                // This one doesn't draw itself at all where nobody can see it.
                let place = if program.ends_with("brave.exe") { "1500,920" } else { "-9000,-9000" };
                command.arg(format!("--window-position={place}")).args(pages);
            }
            command.stdout(Stdio::null()).stderr(Stdio::null());
            // SAFETY: the job is owned right away, and both handles are open.
            unsafe {
                let job = CreateJobObjectW(None, None).unwrap();
                let job = OwnedHandle::from_raw_handle(job.0);
                let process = command.spawn().unwrap();
                let (whole, first) = (job.as_raw_handle(), process.as_raw_handle());
                AssignProcessToJobObject(HANDLE(whole), HANDLE(first)).unwrap();
                Self { job, process, folder: Some(folder) }
            }
        }

        /// Many browsers start themselves a second time.
        fn has(&self, process: u32) -> bool {
            let mut is_ours = BOOL::default();
            // SAFETY: the handle is owned right away, and `is_ours` outlives the call.
            unsafe {
                let kind = PROCESS_QUERY_LIMITED_INFORMATION;
                let Ok(process) = OpenProcess(kind, false, process) else { return false };
                let process = OwnedHandle::from_raw_handle(process.0);
                let job = HANDLE(self.job.as_raw_handle());
                IsProcessInJob(HANDLE(process.as_raw_handle()), Some(job), &mut is_ours).unwrap();
            }
            is_ours.as_bool()
        }
    }

    /// Nothing but our page.
    const CHROMIUM_SETTINGS: [&str; 7] = [
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-sync",
        "--disable-extensions",
        "--window-size=700,500",
    ];
    const FIREFOX_SETTINGS: &str = r#"
        user_pref("browser.aboutwelcome.enabled", false);
        user_pref("browser.preonboarding.enabled", false);
        user_pref("termsofuse.bypassNotification", true);
        user_pref("datareporting.policy.dataSubmissionPolicyBypassNotification", true);
        user_pref("browser.shell.checkDefaultBrowser", false);
        user_pref("browser.startup.homepage_override.mstone", "ignore");
        user_pref("datareporting.policy.dataSubmissionEnabled", false);
        user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
        user_pref("app.update.enabled", false);
        user_pref("browser.tabs.warnOnClose", false);
    "#;

    /// Serves pages whose titles are the last part of their address.
    fn site() -> u16 {
        let site = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = site.local_addr().unwrap().port();
        thread::spawn(move || {
            for visitor in site.incoming() {
                thread::spawn(move || {
                    let Ok(mut visitor) = visitor else { return };
                    let mut asked = [0; 2048];
                    let length = visitor.read(&mut asked).unwrap_or(0);
                    let asked = String::from_utf8_lossy(&asked[..length]).into_owned();
                    let name = asked.split_whitespace().nth(1).unwrap_or("/").replace('/', "");
                    let page = format!("<title>All about {name}</title><p>Hello <input>");
                    let length = page.len();
                    let _ = write!(
                        visitor,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {length}\r\n\
                         Connection: close\r\n\r\n{page}",
                    );
                });
            }
        });
        port
    }

    /// Opens every browser on this PC for a few seconds, each with a folder of its own
    /// and pages from this PC. Whatever else is open is left alone and not looked at.
    #[test]
    #[ignore = "opens browsers for a moment"]
    fn real_browsers_show_their_page_and_leave_it() {
        let folders =
            ["ProgramFiles", "ProgramFiles(x86)"].map(|name| std::env::var(name).unwrap());
        // The name of one of them is enough to try only that one.
        let only = std::env::var("ROOMWRIGHT_TEST_BROWSER").unwrap_or_default();
        let programs = [
            r"Microsoft\Edge\Application\msedge.exe",
            r"Google\Chrome\Application\chrome.exe",
            r"BraveSoftware\Brave-Browser\Application\brave.exe",
            r"Mozilla Firefox\firefox.exe",
        ];
        let port = site();
        let mut browsers = Browsers::new().unwrap();
        let mut failed = Vec::new();
        for program in programs.into_iter().filter(|program| program.contains(&only)) {
            let mut places = folders.iter().map(|folder| PathBuf::from(folder).join(program));
            let Some(program) = places.find(|place| place.is_file()) else {
                println!("{program}: not on this PC");
                continue;
            };
            let started = Instant::now();
            let addresses =
                ["rivers", "clouds"].map(|name| format!("http://127.0.0.1:{port}/{name}"));
            let own = OwnBrowser::start(&program, &addresses);
            let mut find = |what: &str, check: &dyn Fn(&[Page]) -> bool| {
                let deadline = Instant::now() + Duration::from_secs(20);
                loop {
                    let at = Instant::now();
                    let pages = browsers.pages_of(|process| own.has(process)).unwrap();
                    if check(&pages) {
                        println!(
                            "{what} after {:?}, read in {:?}",
                            started.elapsed(),
                            at.elapsed()
                        );
                        return Some(pages);
                    }
                    if Instant::now() > deadline {
                        println!("gave up on {what}: {pages:?}");
                        return None;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            };
            println!("{}", program.display());
            let shows = |name: &'static str| {
                let address = format!("127.0.0.1:{port}/{name}");
                move |pages: &[Page]| {
                    let title = format!("All about {name}");
                    pages.iter().any(|page| {
                        page.title.starts_with(&title)
                            && page.address.as_ref().is_some_and(|it| it.contains(&address))
                    })
                }
            };
            let first = |pages: &[Page]| shows("rivers")(pages) || shows("clouds")(pages);
            let Some(pages) = find("the first page", &first) else {
                failed.push(program);
                continue;
            };
            let window = pages[0].window;
            let other = if shows("rivers")(&pages) { "clouds" } else { "rivers" };
            leave(window, None).unwrap();
            let is_left = find("the other page", &shows(other)).is_some();
            leave(window, None).unwrap();
            let is_closed = find("no page at all", &|pages| pages.is_empty()).is_some();
            if !is_left || !is_closed {
                failed.push(program);
            }
        }
        assert!(failed.is_empty(), "{failed:?}");
    }
}
