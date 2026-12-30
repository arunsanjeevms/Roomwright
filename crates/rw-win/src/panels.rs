//! The panels of Windows itself, such as the Start menu.
//!
//! They lie above every window of every program, also above those that should
//! cover the whole screen.

use std::path::Path;

use rw_proto::{KeyStep, Modifiers};
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow},
};

use crate::{
    WinError,
    input::press_keys,
    system::{process_of, process_path},
};

const ESCAPE: u16 = 0x1B;

/// Programs that show nothing but panels: Start, searching, widgets, notifications
/// and quick settings.
const HOSTS: [&str; 8] = [
    "searchapp.exe",
    "searchhost.exe",
    "searchui.exe",
    "shellexperiencehost.exe",
    "shellhost.exe",
    "startmenuexperiencehost.exe",
    "widgetboard.exe",
    "widgets.exe",
];

/// Those of the program that also shows folders: all open windows at once, and the
/// hidden icons beside the clock.
const OF_THE_EXPLORER: [&str; 5] = [
    "MultitaskingViewFrame",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "Windows.UI.Core.CoreWindow",
    "XamlExplorerHostIslandWindow",
];

/// Closes the panel that is open, if there is one, and says whether there was.
/// Whatever was in use before gets the keyboard back.
///
/// Some take two attempts, for example a search with words in it.
pub fn close() -> Result<bool, WinError> {
    // SAFETY: takes no pointers, and a null window belongs to no program.
    let front = unsafe { GetForegroundWindow() };
    let path = process_path(process_of(front)).unwrap_or_default();
    let file = Path::new(&path).file_name().unwrap_or_default().to_string_lossy();
    if !is_panel(&file, &class_of(front)) {
        return Ok(false);
    }
    press_keys(&[KeyStep::Press { modifiers: Modifiers::default(), key: ESCAPE }])?;
    Ok(true)
}

fn is_panel(file: &str, class: &str) -> bool {
    let file = file.to_lowercase();
    HOSTS.contains(&file.as_str()) || file == "explorer.exe" && OF_THE_EXPLORER.contains(&class)
}

fn class_of(window: HWND) -> String {
    let mut class = [0; 256];
    // SAFETY: Windows gets the length along with the buffer. A window that is gone
    // gives 0.
    let length = unsafe { GetClassNameW(window, &mut class) };
    String::from_utf16_lossy(&class[..usize::try_from(length).unwrap_or(0)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_is_told_from_a_window() {
        assert!(is_panel("SearchHost.exe", "Windows.UI.Core.CoreWindow"));
        assert!(is_panel("StartMenuExperienceHost.exe", ""));
        assert!(is_panel("explorer.exe", "XamlExplorerHostIslandWindow"));
        // A folder, the desktop and the taskbar.
        for class in ["CabinetWClass", "Progman", "Shell_TrayWnd"] {
            assert!(!is_panel("explorer.exe", class), "{class}");
        }
        // A program from the store has such a window too, and Escape means something in it.
        assert!(!is_panel("calculator.exe", "Windows.UI.Core.CoreWindow"));
        assert!(!is_panel("", ""));
    }
}
