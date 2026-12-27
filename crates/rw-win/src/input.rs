//! Presses keys and moves the mouse for a teacher who is helping, and keeps the
//! student's own keyboard and mouse still while a teacher asks for that.

use std::{collections::HashSet, sync::mpsc, thread::JoinHandle, time::Duration};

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
            CallNextHookEx, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
            LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, PostThreadMessageW, SetWindowsHookExW,
            UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_QUIT,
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

/// Turns a teacher's input into Windows input, and remembers what is held down.
#[derive(Default)]
pub struct Injector {
    keys: HashSet<u16>,
    buttons: HashSet<PointerButton>,
}

impl Injector {
    /// Carries out one event on the monitor that the teacher sees.
    pub fn apply(
        &mut self,
        event: InputEvent,
        choice: MonitorChoice,
        monitors: &[MonitorInfo],
    ) -> Result<(), WinError> {
        send(&self.plan(event, choice, monitors))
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
    for step in steps {
        match step {
            KeyStep::Press { modifiers, key } => send(&with_modifiers(*modifiers, *key))?,
            KeyStep::Text(text) => {
                for letter in text.chars() {
                    send(&type_letter(letter))?;
                    std::thread::sleep(KEY_GAP);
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
