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
