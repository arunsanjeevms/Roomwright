//! Presses keys and moves the mouse for a teacher who is helping, and keeps the
//! student's own keyboard and mouse still while a teacher asks for that.

use std::{
    collections::HashSet,
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use rw_proto::{InputEvent, KeyStep, Modifiers, MonitorChoice, MonitorInfo, PointerButton};
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::{
            INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
            KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
            MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
            MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
            MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
            MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, MapVirtualKeyW, SendInput, VIRTUAL_KEY,
        },
        WindowsAndMessaging::{
            CallNextHookEx, GUITHREADINFO, GetGUIThreadInfo, GetMessageW, HC_ACTION,
            KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT,
            PostThreadMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, SetWindowsHookExW,
            UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_NULL, WM_QUIT,
        },
    },
};

use crate::{Doing, WinError};

const CONTROL: u16 = 0x11;
const ALT: u16 = 0x12;
const SHIFT: u16 = 0x10;
const WINDOWS: u16 = 0x5B;
const RETURN: u16 = 0x0D;
/// Between the keys of a saved sequence, so that slow programs keep up.
const KEY_GAP: Duration = Duration::from_millis(12);
/// Between two letters, if the program doesn't show where it writes.
const LETTER_GAP: Duration = Duration::from_millis(20);
/// How long a letter waits for a program that is busy with the one before. Windows itself
/// needs almost a second for the first space after somebody has signed in.
const PROGRAM_PATIENCE: Duration = Duration::from_secs(3);
/// From when a letter is there until the next one, for whatever else it sets off.
const AFTERWARDS: Duration = Duration::from_millis(5);

/// Turns a teacher's input into Windows input, and remembers what is held down.
#[derive(Default)]
pub struct Injector {
    keys: HashSet<u16>,
    buttons: HashSet<PointerButton>,
    letters: Letters,
}

impl Injector {
    /// Carries out one event on the monitor that the teacher sees.
    pub fn apply(
        &mut self,
        event: InputEvent,
        choice: MonitorChoice,
        monitors: &[MonitorInfo],
    ) -> Result<(), WinError> {
        if matches!(event, InputEvent::Text(_)) {
            self.letters.begin(cursor());
        }
        send(&self.plan(event, choice, monitors))
    }

    /// Before a letter, waits until the program in front has taken the one before. That
    /// can take a second.
    fn get_ready(&mut self, event: InputEvent) {
        if matches!(event, InputEvent::Text(_)) {
            self.letters.wait(cursor, PROGRAM_PATIENCE);
        }
    }

    /// What would be sent. Kept apart so that it can be tested without touching
    /// the real mouse.
    fn plan(
        &mut self,
        event: InputEvent,
        choice: MonitorChoice,
        monitors: &[MonitorInfo],
    ) -> Vec<INPUT> {
        match event {
            InputEvent::Move { x, y } => vec![move_to((x, y), choice, monitors)],
            InputEvent::Button { button, down, x, y } => {
                if down {
                    self.buttons.insert(button);
                } else if !self.buttons.remove(&button) {
                    // It went down somewhere else, or before control began.
                    return Vec::new();
                }
                vec![move_to((x, y), choice, monitors), press_button(button, down)]
            }
            InputEvent::Wheel { dx, dy } => {
                let turn = |amount: i16, flag| {
                    (amount != 0).then(|| mouse(0, 0, i32::from(amount) as u32, flag))
                };
                turn(dy, MOUSEEVENTF_WHEEL)
                    .into_iter()
                    .chain(turn(dx, MOUSEEVENTF_HWHEEL))
                    .collect()
            }
            InputEvent::Key { key, down } => {
                if down {
                    self.keys.insert(key);
                } else if !self.keys.remove(&key) {
                    return Vec::new();
                }
                vec![press_key(key, down)]
            }
            InputEvent::Text(letter) => type_letter(letter),
            InputEvent::ReleaseAll => {
                let keys = self.keys.drain().map(|key| press_key(key, false));
                let buttons = self.buttons.drain().map(|button| press_button(button, false));
                keys.chain(buttons).collect()
            }
        }
    }
}

/// Plays a saved key sequence. It takes as long as its pauses.
pub fn press_keys(steps: &[KeyStep]) -> Result<(), WinError> {
    let mut letters = Letters::default();
    for step in steps {
        match step {
            KeyStep::Press { modifiers, key } => send(&with_modifiers(*modifiers, *key))?,
            KeyStep::Text(text) => {
                for letter in text.chars() {
                    letters.begin(cursor());
                    send(&type_letter(letter))?;
                    letters.wait(cursor, PROGRAM_PATIENCE);
                }
            }
            KeyStep::Pause { milliseconds } => {
                std::thread::sleep(Duration::from_millis(u64::from(*milliseconds)));
            }
        }
        std::thread::sleep(KEY_GAP);
    }
    Ok(())
}

/// The text cursor of the program in front: whose it is, and its edges. Many programs draw
/// their own, and Windows doesn't know about that.
type Cursor = (isize, [i32; 4]);

fn cursor() -> Option<Cursor> {
    let mut front =
        GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY: the structure knows its size and outlives the call.
    unsafe { GetGUIThreadInfo(0, &mut front) }.ok()?;
    let at = front.rcCaret;
    (!front.hwndCaret.is_invalid())
        .then_some((front.hwndCaret.0 as isize, [at.left, at.top, at.right, at.bottom]))
}

/// Types one letter after the other.
///
/// Windows only remembers one letter that isn't tied to a key. If several wait for a
/// program, it gets the last one again and again. So each letter has to wait until the one
/// before is there, and the text cursor tells when that is. A program can seem to be ready
/// long before: in Windows 11, letters first go to another program that suggests words.
#[derive(Default)]
struct Letters {
    /// When the last one was sent, and where the text cursor was then.
    last: Option<(Instant, Option<Cursor>)>,
    /// A window whose text cursor stays where it is, whatever is typed.
    unmoved: Option<isize>,
}

impl Letters {
    /// Call it right before a letter is sent.
    fn begin(&mut self, cursor: Option<Cursor>) {
        self.last = Some((Instant::now(), cursor));
    }

    /// Waits until the last letter is there.
    fn wait(&mut self, cursor: impl Fn() -> Option<Cursor>, patience: Duration) {
        let Some((sent, before)) = self.last.take() else { return };
        let window = before.map(|(window, _)| window);
        if window.is_some() && window != self.unmoved {
            while cursor() == before {
                if sent.elapsed() > patience {
                    self.unmoved = window;
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            return std::thread::sleep(AFTERWARDS);
        }
        std::thread::sleep(LETTER_GAP.saturating_sub(sent.elapsed()));
        wait_for_program();
        if window.is_some() && cursor() != before {
            self.unmoved = None;
        }
    }
}

/// Waits until the program in front answers.
fn wait_for_program() {
    let mut front =
        GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY: the structure knows its size and outlives the call. Windows checks the
    // window, and the message means nothing to anyone.
    unsafe {
        if GetGUIThreadInfo(0, &mut front).is_err() {
            return;
        }
        let window = if front.hwndFocus.is_invalid() { front.hwndActive } else { front.hwndFocus };
        if window.is_invalid() {
            return;
        }
        // The first one may come before the letter, but the second comes after it.
        for _ in 0..2 {
            let (none, how) = ((WPARAM(0), LPARAM(0)), SMTO_ABORTIFHUNG);
            let patience = PROGRAM_PATIENCE.as_millis() as u32;
            SendMessageTimeoutW(window, WM_NULL, none.0, none.1, how, patience, None);
        }
    }
}

/// Carries out what somebody does from elsewhere, one thing after the other. It has a
/// thread of its own, because nothing else should have to wait for a busy program.
pub struct InputQueue {
    events: mpsc::Sender<Waiting>,
    /// Goes up whenever all is let go. What was still waiting then is forgotten.
    round: Arc<AtomicU64>,
}

struct Waiting {
    round: u64,
    event: InputEvent,
    choice: MonitorChoice,
}

impl InputQueue {
    /// `carry_out` gets every event when it is its turn.
    pub fn new(
        carry_out: impl FnMut(&mut Injector, InputEvent, MonitorChoice) + Send + 'static,
    ) -> io::Result<Self> {
        Self::start(Injector::get_ready, carry_out)
    }

    fn start(
        get_ready: impl Fn(&mut Injector, InputEvent) + Send + 'static,
        mut carry_out: impl FnMut(&mut Injector, InputEvent, MonitorChoice) + Send + 'static,
    ) -> io::Result<Self> {
        let (events, waiting) = mpsc::channel::<Waiting>();
        let round = Arc::<AtomicU64>::default();
        let now = Arc::clone(&round);
        std::thread::Builder::new().name("rw-input".into()).spawn(move || {
            let mut injector = Injector::default();
            for Waiting { round, event, choice } in waiting {
                let is_wanted = || round == now.load(Ordering::Acquire);
                if is_wanted() {
                    get_ready(&mut injector, event);
                }
                // That may have changed in the meantime.
                if is_wanted() {
                    carry_out(&mut injector, event, choice);
                }
            }
            // Nobody is left who could let go.
            carry_out(&mut injector, InputEvent::ReleaseAll, MonitorChoice::Primary);
        })?;
        Ok(Self { events, round })
    }

    pub fn add(&self, event: InputEvent, choice: MonitorChoice) {
        let round = match event {
            InputEvent::ReleaseAll => self.round.fetch_add(1, Ordering::AcqRel) + 1,
            _ => self.round.load(Ordering::Acquire),
        };
        // It only ends with the program.
        let _ = self.events.send(Waiting { round, event, choice });
    }
}

impl Drop for InputQueue {
    fn drop(&mut self) {
        self.round.fetch_add(1, Ordering::AcqRel);
    }
}

fn send(inputs: &[INPUT]) -> Result<(), WinError> {
    if inputs.is_empty() {
        return Ok(());
    }
    // SAFETY: the size given is that of the elements in the slice.
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    if sent as usize == inputs.len() {
        return Ok(());
    }
    // Windows refuses while a sign-in screen or a program with more rights is in
    // front.
    Err(windows::core::Error::from_thread()).doing("passing on a key or mouse click")
}

fn with_modifiers(modifiers: Modifiers, key: u16) -> Vec<INPUT> {
    let held: Vec<u16> = [
        (modifiers.control, CONTROL),
        (modifiers.alt, ALT),
        (modifiers.shift, SHIFT),
        (modifiers.windows, WINDOWS),
    ]
    .into_iter()
    .filter_map(|(wanted, key)| wanted.then_some(key))
    .collect();
    let down = held.iter().chain([&key]).map(|key| press_key(*key, true));
    let up = [&key].into_iter().chain(held.iter().rev()).map(|key| press_key(*key, false));
    down.chain(up).collect()
}

fn type_letter(letter: char) -> Vec<INPUT> {
    if letter == '\n' || letter == '\r' {
        return vec![press_key(RETURN, true), press_key(RETURN, false)];
    }
    let mut units = [0u16; 2];
    let units = letter.encode_utf16(&mut units);
    let press = |unit: u16, flags| keyboard(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE | flags);
    let down = units.iter().map(|unit| press(*unit, KEYBD_EVENT_FLAGS(0)));
    let up = units.iter().map(|unit| press(*unit, KEYEVENTF_KEYUP));
    down.chain(up).collect()
}

fn press_key(key: u16, down: bool) -> INPUT {
    // SAFETY: only looks up a table.
    let scan = unsafe { MapVirtualKeyW(u32::from(key), MAPVK_VK_TO_VSC) } as u16;
    let mut flags = if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
    if is_extended(key) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    keyboard(VIRTUAL_KEY(key), scan, flags)
}

/// Keys that share a code with the number pad: arrows, Home, Insert and their
/// neighbours, the Windows and menu keys, and Num Lock.
fn is_extended(key: u16) -> bool {
    matches!(key, 0x21..=0x28 | 0x2D | 0x2E | 0x5B..=0x5D | 0x6F | 0x90 | 0xA3 | 0xA5)
}

fn keyboard(key: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let input = KEYBDINPUT { wVk: key, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: input } }
}

fn mouse(x: i32, y: i32, data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    let input =
        MOUSEINPUT { dx: x, dy: y, mouseData: data, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: input } }
}

fn press_button(button: PointerButton, down: bool) -> INPUT {
    let (data, on, off) = match button {
        PointerButton::Left => (0, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        PointerButton::Right => (0, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        PointerButton::Middle => (0, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        PointerButton::Back => (1, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP),
        PointerButton::Forward => (2, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP),
    };
    mouse(0, 0, data, if down { on } else { off })
}

fn move_to(at: (u16, u16), choice: MonitorChoice, monitors: &[MonitorInfo]) -> INPUT {
    let (x, y) = on_desktop(at, choice, monitors);
    mouse(x, y, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)
}

/// From a place in the picture, from 0 to 65535 each way, to the dot that it shows
/// on the desktop. `None` if there are no monitors.
pub fn dot(
    (x, y): (u16, u16),
    choice: MonitorChoice,
    monitors: &[MonitorInfo],
) -> Option<(i32, i32)> {
    let whole = bounds(monitors.iter());
    let seen = match choice {
        MonitorChoice::All => whole,
        MonitorChoice::Primary => bounds(monitors.iter().filter(|monitor| monitor.primary).take(1)),
        MonitorChoice::Index(index) => bounds(monitors.iter().skip(usize::from(index)).take(1)),
    };
    let [left, top, right, bottom] = seen.or(whole)?;
    let place =
        |part: u16, from: i64, to: i64| (from + (i64::from(part) * (to - from) / 65536)) as i32;
    Some((place(x, left, right), place(y, top, bottom)))
}

/// From a place in the picture to the same place on the whole desktop, from 0 to
/// 65535 each way again.
fn on_desktop(at: (u16, u16), choice: MonitorChoice, monitors: &[MonitorInfo]) -> (i32, i32) {
    let (Some((x, y)), Some([left, top, right, bottom])) =
        (dot(at, choice, monitors), bounds(monitors.iter()))
    else {
        return (i32::from(at.0), i32::from(at.1));
    };
    // The middle of the dot.
    let part = |dot: i32, start: i64, end: i64| {
        (((i64::from(dot) - start) * 2 + 1) * 32768 / (end - start).max(1)) as i32
    };
    (part(x, left, right), part(y, top, bottom))
}

/// Left, top, right and bottom around some monitors.
fn bounds<'a>(monitors: impl Iterator<Item = &'a MonitorInfo>) -> Option<[i64; 4]> {
    let edges = monitors.map(|monitor| {
        let (left, top) = (i64::from(monitor.left), i64::from(monitor.top));
        [left, top, left + i64::from(monitor.width), top + i64::from(monitor.height)]
    });
    edges.reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

/// Keeps this session's keyboard and mouse from doing anything, until it is
/// dropped. Input passed on by a teacher still works, and so does
/// Ctrl+Alt+Del. If this program ends for any reason, Windows ends the lock.
///
/// It doesn't hold while a program with administrator rights is in front.
pub struct InputLock {
    thread: u32,
    task: Option<JoinHandle<()>>,
}

impl InputLock {
    pub fn engage() -> Result<Self, WinError> {
        let (report, outcome) = mpsc::channel();
        let task = std::thread::Builder::new()
            .name("rw-lock".into())
            .spawn(move || hold(&report))
            .map_err(|error| WinError {
                doing: "starting the keyboard lock",
                source: error.into(),
            })?;
        match outcome.recv() {
            Ok(Ok(thread)) => Ok(Self { thread, task: Some(task) }),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(windows::core::Error::from_thread()).doing("locking the keyboard"),
        }
    }
}

impl Drop for InputLock {
    fn drop(&mut self) {
        // SAFETY: only posts a message to our own thread.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
    }
}

/// Windows calls hooks on the thread that set them, so that thread has to keep
/// reading messages.
fn hold(report: &mpsc::Sender<Result<u32, WinError>>) {
    // SAFETY: both functions are valid for as long as the program runs, and both
    // hooks are removed before this function returns.
    let hooks = unsafe {
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0).and_then(|keyboard| {
            SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0)
                .inspect_err(|_| {
                    let _ = UnhookWindowsHookEx(keyboard);
                })
                .map(|mouse| [keyboard, mouse])
        })
    };
    let hooks = match hooks.doing("locking the keyboard and mouse") {
        Ok(hooks) => hooks,
        Err(error) => {
            let _ = report.send(Err(error));
            return;
        }
    };
    let mut message = MSG::default();
    // SAFETY: `message` outlives each call. Reporting happens after the hooks are
    // in place, so the lock is real when `engage` returns.
    unsafe {
        let _ = report.send(Ok(GetCurrentThreadId()));
        while GetMessageW(&mut message, None, 0, 0).as_bool() {}
        for hook in hooks {
            let _ = UnhookWindowsHookEx(hook);
        }
    }
}

/// Any answer but zero keeps the event from everyone else.
const SWALLOWED: LRESULT = LRESULT(1);

unsafe extern "system" fn on_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    // SAFETY: for this code, Windows passes a pointer to this structure.
    let own = code == HC_ACTION as i32
        && unsafe { !(*(data.0 as *const KBDLLHOOKSTRUCT)).flags.contains(LLKHF_INJECTED) };
    if own {
        return SWALLOWED;
    }
    // SAFETY: passes on exactly what came in.
    unsafe { CallNextHookEx(None, code, message, data) }
}

unsafe extern "system" fn on_mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    // SAFETY: for this code, Windows passes a pointer to this structure.
    let own = code == HC_ACTION as i32
        && unsafe { (*(data.0 as *const MSLLHOOKSTRUCT)).flags & LLMHF_INJECTED == 0 };
    if own {
        return SWALLOWED;
    }
    // SAFETY: passes on exactly what came in.
    unsafe { CallNextHookEx(None, code, message, data) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(left: i32, top: i32, width: u32, height: u32, primary: bool) -> MonitorInfo {
        MonitorInfo { name: String::new(), left, top, width, height, primary }
    }

    /// The pixel that Windows would pick for a place on the whole desktop.
    fn pixel(at: (i32, i32), monitors: &[MonitorInfo]) -> (i64, i64) {
        let [left, top, right, bottom] = bounds(monitors.iter()).unwrap();
        let place = |part: i32, start, end| start + (i64::from(part) * (end - start)) / 65536;
        (place(at.0, left, right), place(at.1, top, bottom))
    }

    #[test]
    fn clicks_land_on_the_dot_the_teacher_sees() {
        let monitors = [monitor(0, 0, 1920, 1080, true), monitor(-1280, 200, 1280, 1024, false)];
        let part = |dot: u32, size: u32| ((dot * 65536 + size / 2) / size) as u16;
        for (x, y) in [(0, 0), (1, 1), (959, 541), (1919, 1079)] {
            let seen = (part(x, 1920), part(y, 1080));
            let at = on_desktop(seen, MonitorChoice::Primary, &monitors);
            let (dx, dy) = pixel(at, &monitors);
            assert!(
                (dx - i64::from(x)).abs() <= 1 && (dy - i64::from(y)).abs() <= 1,
                "{x},{y}: {dx},{dy}"
            );
            let same = dot(seen, MonitorChoice::Primary, &monitors).unwrap();
            assert_eq!((i64::from(same.0), i64::from(same.1)), (dx, dy));
        }
        let second = on_desktop((32768, 32768), MonitorChoice::Index(1), &monitors);
        assert_eq!(pixel(second, &monitors), (-640, 712));
        let all = on_desktop((0, 0), MonitorChoice::All, &monitors);
        assert_eq!(pixel(all, &monitors), (-1280, 0));
        // A monitor that has just been unplugged doesn't break anything.
        let gone = on_desktop((0, 0), MonitorChoice::Index(5), &monitors);
        assert_eq!(pixel(gone, &monitors), (-1280, 0));
        assert_eq!(on_desktop((7, 8), MonitorChoice::Primary, &[]).0.signum(), 1);
        assert_eq!(dot((7, 8), MonitorChoice::Primary, &[]), None);
    }

    #[test]
    fn held_keys_and_buttons_are_let_go() {
        let monitors = [monitor(0, 0, 800, 600, true)];
        let mut injector = Injector::default();
        let mut plan = |event| injector.plan(event, MonitorChoice::Primary, &monitors).len();
        assert_eq!(plan(InputEvent::Key { key: CONTROL, down: true }), 1);
        assert_eq!(plan(InputEvent::Key { key: 0x43, down: true }), 1);
        assert_eq!(plan(InputEvent::Key { key: 0x43, down: false }), 1);
        assert_eq!(plan(InputEvent::Key { key: 0x43, down: false }), 0, "it is up already");
        let down = InputEvent::Button { button: PointerButton::Left, down: true, x: 0, y: 0 };
        assert_eq!(plan(down), 2);
        assert_eq!(plan(InputEvent::ReleaseAll), 2, "Ctrl and the left button");
        assert_eq!(plan(InputEvent::ReleaseAll), 0);
    }

    #[test]
    fn text_is_typed_whatever_the_keyboard_layout() {
        assert_eq!(type_letter('ß').len(), 2);
        assert_eq!(type_letter('🙂').len(), 4, "two halves, each pressed and released");
        // SAFETY: these are keyboard inputs.
        let codes: Vec<u16> =
            type_letter('é').iter().map(|input| unsafe { input.Anonymous.ki.wScan }).collect();
        assert_eq!(codes, [0xE9, 0xE9]);
        // SAFETY: as above.
        assert_eq!(unsafe { type_letter('\n')[0].Anonymous.ki.wVk.0 }, RETURN);
    }

    #[test]
    fn whatever_waits_is_forgotten_when_all_is_let_go() {
        let (seen, sees) = mpsc::channel();
        let (go, may_go) = mpsc::channel::<()>();
        let (waits, waiting) = mpsc::channel();
        // A program that is busy before every b.
        let is_busy = move |_: &mut Injector, event| {
            if event == InputEvent::Text('b') {
                let _ = waits.send(());
                let _ = may_go.recv();
            }
        };
        let queue = InputQueue::start(is_busy, move |_, event, _| {
            let _ = seen.send(event);
        })
        .unwrap();
        let add = |event| queue.add(event, MonitorChoice::Primary);
        let next = || sees.recv_timeout(Duration::from_secs(10)).unwrap();
        let until_busy = || waiting.recv_timeout(Duration::from_secs(10)).unwrap();
        "abc".chars().for_each(|letter| add(InputEvent::Text(letter)));
        assert_eq!(next(), InputEvent::Text('a'));
        until_busy();
        add(InputEvent::ReleaseAll);
        add(InputEvent::Text('d'));
        go.send(()).unwrap();
        assert_eq!([next(), next()], [InputEvent::ReleaseAll, InputEvent::Text('d')]);

        "abc".chars().for_each(|letter| add(InputEvent::Text(letter)));
        assert_eq!(next(), InputEvent::Text('a'));
        until_busy();
        drop(queue);
        go.send(()).unwrap();
        assert_eq!(next(), InputEvent::ReleaseAll, "no key stays down");
        assert!(sees.recv_timeout(Duration::from_secs(10)).is_err(), "and nothing comes later");
    }

    #[test]
    fn a_letter_waits_until_the_text_cursor_has_moved() {
        let (began, patience) = (Instant::now(), Duration::from_millis(400));
        let at = |x: i32| Some((7, [x, 0, x + 1, 18]));
        // The program needs a while for this letter.
        let slow = || at(if began.elapsed() < Duration::from_millis(150) { 16 } else { 24 });
        let mut letters = Letters::default();
        letters.begin(slow());
        letters.wait(slow, patience);
        assert!((150..400).contains(&began.elapsed().as_millis()), "{:?}", began.elapsed());

        // This one doesn't take letters at all. Only the first one waits for long.
        let time = |letters: &mut Letters| {
            let since = Instant::now();
            letters.begin(at(16));
            letters.wait(|| at(16), patience);
            since.elapsed()
        };
        assert!(time(&mut letters) > patience);
        assert_eq!(letters.unmoved, Some(7));
        assert!(time(&mut letters) >= LETTER_GAP);
        assert_eq!(letters.unmoved, Some(7));
        // Now it does.
        letters.begin(at(16));
        letters.wait(|| at(24), patience);
        assert_eq!(letters.unmoved, None);
    }

    #[test]
    fn combinations_are_released_in_reverse() {
        let modifiers = Modifiers { control: true, shift: true, ..Modifiers::default() };
        let keys: Vec<(u16, bool)> = with_modifiers(modifiers, 0x1B)
            .iter()
            .map(|input| {
                // SAFETY: these are keyboard inputs.
                let input = unsafe { input.Anonymous.ki };
                (input.wVk.0, !input.dwFlags.contains(KEYEVENTF_KEYUP))
            })
            .collect();
        let expected = [
            (CONTROL, true),
            (SHIFT, true),
            (0x1B, true),
            (0x1B, false),
            (SHIFT, false),
            (CONTROL, false),
        ];
        assert_eq!(keys, expected);
    }

    #[test]
    #[ignore = "locks the real keyboard and mouse; only for the test PC"]
    fn the_lock_ends_when_it_is_dropped() {
        let lock = InputLock::engage().unwrap();
        std::thread::sleep(Duration::from_secs(3));
        drop(lock);
    }
}
