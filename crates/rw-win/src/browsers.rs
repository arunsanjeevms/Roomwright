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
                UIA_HasKeyboardFocusPropertyId, UIA_NamePropertyId, UIA_ValueValuePropertyId,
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

/// Browsers by the name of their file, what their windows are called at the end, and how
/// their private windows can be told from the others.
const BROWSERS: [(&str, &str, Private); 11] = [
    ("msedge.exe", "Edge", Private::Said),
    ("chrome.exe", "Chrome", Private::Said),
    ("firefox.exe", "Firefox", Private::AfterName("Mozilla Firefox")),
    ("brave.exe", "Brave", Private::Said),
    ("vivaldi.exe", "Vivaldi", Private::Unknown),
    ("opera.exe", "Opera", Private::Unknown),
    ("chromium.exe", "Chromium", Private::Said),
    ("librewolf.exe", "LibreWolf", Private::AfterName("LibreWolf")),
    ("waterfox.exe", "Waterfox", Private::AfterName("Waterfox")),
    ("floorp.exe", "Floorp", Private::AfterName("Floorp")),
    ("zen.exe", "Zen Browser", Private::AfterName("Zen Browser")),
];

/// Where a browser says that a window is private.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Private {
    /// In brackets after its name, but some do so only for people who can't see how dark
    /// the window is.
    Said,
    /// The title of any other window ends with exactly this name.
    AfterName(&'static str),
    /// Nobody here has found out.
    Unknown,
}
/// How address bars call themselves: the end of the class in Chromium and whatever is
/// made from it, and the name in Firefox.
const CHROMIUM_BAR: &str = "OmniboxViewViews";
const FIREFOX_BAR: &str = "urlbar-input";
/// The part right inside a window of Chromium that is called what the window is called
/// for people who can't see it. Edge says it in the title as well.
const CHROMIUM_ROOT: &str = "BrowserRootView";
const EDGE_PRIVATE: &str = "[InPrivate]";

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
    known: HashMap<u32, Option<Browser>>,
    seen: HashMap<u64, Seen>,
    _com: Com,
}

/// What a browser is called, and how it marks private windows.
type Browser = (&'static str, Private);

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
                    UIA_NamePropertyId,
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
        let (known, seen) = (HashMap::new(), HashMap::new());
        Ok(Self { automation, walker, wanted, known, seen, _com: com })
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
            if let Some((browser, _)) = self.browser_of(process) {
                pages.push(self.look_at(handle, page_title(&title, browser)));
            }
        }
        self.known.retain(|process, _| processes.contains(process));
        self.seen.retain(|window, _| pages.iter().any(|page| page.window == *window));
        Ok(pages)
    }

    /// The page in this window, if somebody may take note of it. There is none unless it
    /// is certain that the window isn't a private one.
    pub fn page_to_note(&mut self, window: u64) -> Result<Option<Page>, WinError> {
        let open = windows()?;
        self.known.retain(|process, _| open.iter().any(|open| open.process == *process));
        self.seen.retain(|window, _| open.iter().any(|open| open.handle.0 as u64 == *window));
        let is_it = |open: &Window| open.handle.0 as u64 == window;
        let Some(Window { handle, process, title }) = open.into_iter().find(is_it) else {
            return Ok(None);
        };
        let Some((browser, private)) = self.browser_of(process) else { return Ok(None) };
        let title = match private {
            Private::Said if title.contains(EDGE_PRIVATE) => return Ok(None),
            Private::Said => match self.spoken_title(handle) {
                Some(spoken) if is_plain(&title, &spoken) => {
                    without_profile(page_title(&title, browser), page_title(&spoken, browser))
                }
                _ => return Ok(None),
            },
            Private::AfterName(name) if ends_with_name(&title, name) => page_title(&title, browser),
            Private::AfterName(_) | Private::Unknown => return Ok(None),
        };
        Ok(Some(self.look_at(handle, title)))
    }

    fn browser_of(&mut self, process: u32) -> Option<Browser> {
        let find = || process_path(process).as_deref().and_then(browser_in);
        *self.known.entry(process).or_insert_with(find)
    }

    /// What a window of Chromium is called for people who can't see it.
    fn spoken_title(&self, window: HWND) -> Option<String> {
        // SAFETY: COM is running on this thread, and Windows checks the handle.
        unsafe {
            let window = self.automation.ElementFromHandleBuildCache(window, &self.wanted).ok()?;
            let mut part =
                self.walker.GetFirstChildElementBuildCache(&window, &self.wanted).ok()?;
            for _ in 0..MOST_PARTS {
                let class = String::from_utf16_lossy(&part.CachedClassName().ok()?);
                if class.ends_with(CHROMIUM_ROOT) {
                    return part.CachedName().ok().map(|name| String::from_utf16_lossy(&name));
                }
                part = self.walker.GetNextSiblingElementBuildCache(&part, &self.wanted).ok()?;
            }
        }
        None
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
fn browser_in(path: &str) -> Option<Browser> {
    let file = path.rsplit('\\').next().unwrap_or(path);
    let known = BROWSERS.iter().find(|(known, ..)| known.eq_ignore_ascii_case(file));
    known.map(|(_, name, private)| (*name, *private))
}

const DASHES: [&str; 3] = [" - ", " \u{2013} ", " \u{2014} "];

fn last_dash(title: &str) -> Option<usize> {
    DASHES.iter().filter_map(|dash| title.rfind(dash)).max()
}

/// Whether the browser adds nothing in brackets to the title for people who can't see the
/// window. It may add who the window belongs to, and that the page makes a sound.
fn is_plain(title: &str, spoken: &str) -> bool {
    // Edge has a space without any width in its name, but not in both.
    let [title, spoken] = [title, spoken].map(|text| text.replace('\u{200B}', ""));
    let Some(name) = last_dash(&title).map(|dash| &title[dash..]) else { return false };
    let Some(at) = spoken.rfind(name) else { return false };
    let more = &spoken[at + name.len()..];
    more.is_empty() || DASHES.iter().any(|dash| more.starts_with(dash))
}

/// Edge puts the name of a profile after the title of the page, but it doesn't say so.
fn without_profile<'a>(title: &'a str, spoken: &str) -> &'a str {
    let more = title.strip_prefix(spoken).filter(|_| !spoken.is_empty());
    let has_more = more.is_some_and(|more| DASHES.iter().any(|dash| more.starts_with(dash)));
    if has_more { &title[..spoken.len()] } else { title }
}

/// Whether nothing but the name of the browser comes after the title of the page.
fn ends_with_name(title: &str, name: &str) -> bool {
    let Some(before) = title.strip_suffix(name) else { return false };
    before.is_empty() || DASHES.iter().any(|dash| before.ends_with(dash))
}

/// The title of a page from that of its window, which ends with the browser's name.
fn page_title<'a>(window: &'a str, browser: &str) -> &'a str {
    match last_dash(window) {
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
    fn a_window_is_private_unless_it_is_certain_that_it_isnt() {
        let chrome = "Rivers - Google Chrome";
        for (spoken, plain) in [
            ("Rivers - Google Chrome", true),
            ("Rivers - Google Chrome - Amira (hill-road.example)", true),
            ("Rivers - Audio playing - Google Chrome", true),
            ("Rivers - Google Chrome (Incognito)", false),
            ("Rivers - Audio playing - Google Chrome (Guest)", false),
            ("Rivers - Google Chrome\u{ff08}\u{65e0}\u{75d5}\u{ff09}", false),
            ("(Incognito) Rivers", false),
            ("", false),
        ] {
            assert_eq!(is_plain(chrome, spoken), plain, "{spoken}");
        }
        let edge = "Rivers - Profile 1 - Microsoft\u{200B} Edge";
        assert!(is_plain(edge, "Rivers - Microsoft Edge"));
        assert!(!is_plain(edge, "Rivers - Microsoft Edge (InPrivate)"));
        assert_eq!(without_profile("Rivers - Profile 1", "Rivers"), "Rivers");
        assert_eq!(without_profile("Rivers", "Rivers - Audio playing"), "Rivers");
        assert_eq!(without_profile("Riverside", "River"), "Riverside");
        assert_eq!(without_profile(" - Profile 1", ""), " - Profile 1");
        // A page can't pass itself off as an ordinary window.
        let page = "x - Google Chrome - Google Chrome";
        assert!(!is_plain(page, &format!("{page} (Incognito)")));
        assert!(!is_plain("Rivers", "Rivers"));
        for (title, plain) in [
            ("Rivers \u{2014} Mozilla Firefox", true),
            ("Mozilla Firefox", true),
            ("Rivers \u{2014} Mozilla Firefox Private Browsing", false),
            ("Rivers \u{2014} Navigation priv\u{e9}e de Mozilla Firefox", false),
            ("Rivers", false),
        ] {
            assert_eq!(ends_with_name(title, "Mozilla Firefox"), plain, "{title}");
        }
    }

    #[test]
    fn browsers_are_known_by_their_file() {
        assert_eq!(
            browser_in(r"C:\Program Files\Google\Chrome\Application\CHROME.EXE"),
            Some(("Chrome", Private::Said))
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
            Self::start_with(program, None, pages)
        }

        /// Chromium takes the option before its pages, and Firefox before each of them.
        fn start_with(program: &PathBuf, option: Option<&str>, pages: &[String]) -> Self {
            let folder = tempfile::tempdir().unwrap();
            let mut command = Command::new(program);
            if program.ends_with("firefox.exe") {
                command.args(["-no-remote", "-profile"]).arg(folder.path());
                std::fs::write(folder.path().join("user.js"), FIREFOX_SETTINGS).unwrap();
                let before = option.unwrap_or("-url");
                command.args(pages.iter().flat_map(|page| [before, page.as_str()]));
            } else {
                let mut own = std::ffi::OsString::from("--user-data-dir=");
                own.push(folder.path());
                command.arg(own).args(CHROMIUM_SETTINGS).args(option);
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

    /// The browsers on this PC that the tests know. The name of one of them is enough to
    /// try only that one.
    fn installed() -> Vec<PathBuf> {
        let folders =
            ["ProgramFiles", "ProgramFiles(x86)"].map(|name| std::env::var(name).unwrap());
        let only = std::env::var("ROOMWRIGHT_TEST_BROWSER").unwrap_or_default();
        let programs = [
            r"Microsoft\Edge\Application\msedge.exe",
            r"Google\Chrome\Application\chrome.exe",
            r"BraveSoftware\Brave-Browser\Application\brave.exe",
            r"Mozilla Firefox\firefox.exe",
        ];
        let find = |program: &str| {
            let mut places = folders.iter().map(|folder| PathBuf::from(folder).join(program));
            let place = places.find(|place| place.is_file());
            if place.is_none() {
                println!("{program}: not on this PC");
            }
            place
        };
        programs.into_iter().filter(|program| program.contains(&only)).filter_map(find).collect()
    }

    /// Opens every browser on this PC for a few seconds, each with a folder of its own
    /// and pages from this PC. Whatever else is open is left alone and not looked at.
    #[test]
    #[ignore = "opens browsers for a moment"]
    fn real_browsers_show_their_page_and_leave_it() {
        let port = site();
        let mut browsers = Browsers::new().unwrap();
        let mut failed = Vec::new();
        for program in installed() {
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

    /// Opens an ordinary and a private window of every browser on this PC.
    #[test]
    #[ignore = "opens browsers for a moment"]
    fn real_private_windows_are_left_alone() {
        let port = site();
        let mut browsers = Browsers::new().unwrap();
        let mut failed = Vec::new();
        for program in installed() {
            for is_private in [false, true] {
                let option = is_private.then(|| match program.file_stem().unwrap().to_str() {
                    Some("msedge") => "--inprivate",
                    Some("firefox") => "-private-window",
                    _ => "--incognito",
                });
                let page = format!("http://127.0.0.1:{port}/rivers");
                let own = OwnBrowser::start_with(&program, option, &[page]);
                let deadline = Instant::now() + Duration::from_secs(20);
                let mut noted = None;
                let mut looks = 0;
                while noted.is_none() && looks < 20 && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(100));
                    let is_it =
                        |open: &Window| own.has(open.process) && open.title.contains("rivers");
                    if let Some(window) = windows().unwrap().into_iter().find(is_it) {
                        noted = browsers.page_to_note(window.handle.0 as u64).unwrap();
                        looks += u32::from(is_private);
                    }
                }
                println!("{} private: {is_private}, {noted:?}", program.display());
                let address = format!("127.0.0.1:{port}/rivers");
                let is_right = match &noted {
                    Some(page) => !is_private && page.address.as_ref().unwrap().contains(&address),
                    None => is_private && looks > 0,
                };
                if !is_right {
                    failed.push((program.clone(), is_private));
                }
            }
        }
        assert!(failed.is_empty(), "{failed:?}");
    }
}
