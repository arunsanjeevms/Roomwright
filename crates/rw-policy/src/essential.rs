//! Programs no rule may block, because Windows, an accessibility need or
//! Roomwright itself depends on them.

use crate::{paths, wildcard};

/// Where this PC keeps Windows and Roomwright.
///
/// Essential programs only count as such in these places. Otherwise a student
/// could rename a game to `explorer.exe`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedDirs {
    windows: String,
    roomwright: String,
}

impl TrustedDirs {
    /// Takes the full paths of both folders, such as `C:\Windows` and
    /// `C:\Program Files\Roomwright`, or returns `None` if either isn't one.
    pub fn new(windows: &str, roomwright: &str) -> Option<Self> {
        let full = |path| Some(paths::tidy(path)).filter(|path| paths::is_full(path));
        Some(Self { windows: full(windows)?, roomwright: full(roomwright)? })
    }
}

const OUR_PROGRAMS: &str = "roomwright-*.exe";

const WINDOWS_PROGRAMS: &[&str] = &[
    // Entries for the kernel itself, which have no file.
    "[System Process]",
    "System Idle Process",
    "System",
    "Registry",
    "Secure System",
    "Memory Compression",
    // Starting up, signing in and keeping a session alive.
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "LsaIso.exe",
    "NgcIso.exe",
    "svchost.exe",
    "fontdrvhost.exe",
    "dwm.exe",
    "userinit.exe",
    "LogonUI.exe",
    "LockApp.exe",
    "LockAppHost.exe",
    "consent.exe",
    "CredentialUIBroker.exe",
    "CredDialogHost.exe",
    "AccountsControlHost.exe",
    "Microsoft.AAD.BrokerPlugin.exe",
    // The desktop, taskbar, Start menu and search.
    "explorer.exe",
    "sihost.exe",
    "ShellHost.exe",
    "ShellExperienceHost.exe",
    "StartMenuExperienceHost.exe",
    "SearchHost.exe",
    "SearchApp.exe",
    "ApplicationFrameHost.exe",
    "SecurityHealthSystray.exe",
    // Helpers that work for other programs, including ones a teacher allows.
    // Task Manager isn't here: nothing breaks without it.
    "taskhostw.exe",
    "dllhost.exe",
    "RuntimeBroker.exe",
    "backgroundTaskHost.exe",
    "conhost.exe",
    "ctfmon.exe",
    "smartscreen.exe",
    "PickerHost.exe",
    "FilePicker.exe",
    "prevhost.exe",
    "PrintDialog.exe",
    "PrintIsolationHost.exe",
    "splwow64.exe",
    "spoolsv.exe",
    "audiodg.exe",
    "WerFault.exe",
    // Accessibility.
    "Narrator.exe",
    "NarratorQuickStart.exe",
    "Magnify.exe",
    "osk.exe",
    "TabTip.exe",
    "TextInputHost.exe",
    "VoiceAccess.exe",
    "LiveCaptions.exe",
    "sapisvr.exe",
    "SpeechRuntime.exe",
    "AtBroker.exe",
    "Utilman.exe",
    "sethc.exe",
    "EaseOfAccessDialog.exe",
];

/// The parts of the Windows directory that students can't add files to. The rest
/// can't be trusted: anyone may copy a program into `Temp`, `Tasks`,
/// `System32\Tasks` and several others.
const PROTECTED_FOLDERS: &[&str] =
    &["", "System32", "SysWOW64", r"Speech\Common", r"System32\Speech_OneCore\Common"];

/// Holds a protected folder for each part of the shell.
const SHELL_PACKAGES: &str = "SystemApps";

/// The touch keyboard, which Windows keeps outside its own directory.
const TOUCH_KEYBOARD: &str = r"Program Files\Common Files\microsoft shared\ink\TabTip.exe";

/// Whether a program must keep running whatever the rules say.
///
/// Without a `path` the name is taken at its word. Windows withholds the paths
/// of its most protected programs, and closing one of those can crash the PC.
pub(crate) fn is_essential(name: &str, path: Option<&str>, dirs: &TrustedDirs) -> bool {
    let Some(path) = path else {
        return is_windows_name(name) || wildcard::matches(OUR_PROGRAMS, name);
    };
    is_part_of_windows(path, &dirs.windows) || is_ours(path, &dirs.roomwright)
}

fn is_windows_name(name: &str) -> bool {
    WINDOWS_PROGRAMS.iter().any(|known| known.eq_ignore_ascii_case(name))
}

fn is_part_of_windows(path: &str, windows: &str) -> bool {
    let Some(place) = paths::below(path, windows) else {
        return is_touch_keyboard(path, windows);
    };
    let (folder, name) = split_name(place);
    let protected = PROTECTED_FOLDERS.iter().any(|known| known.eq_ignore_ascii_case(folder))
        || paths::below(place, SHELL_PACKAGES).is_some();
    protected && is_windows_name(name)
}

fn is_touch_keyboard(path: &str, windows: &str) -> bool {
    let (drive, _) = windows.split_once('\\').unwrap_or((windows, ""));
    paths::below(path, drive).is_some_and(|place| place.eq_ignore_ascii_case(TOUCH_KEYBOARD))
}

fn is_ours(path: &str, roomwright: &str) -> bool {
    paths::below(path, roomwright)
        .is_some_and(|place| wildcard::matches(OUR_PROGRAMS, split_name(place).1))
}

fn split_name(path: &str) -> (&str, &str) {
    path.rsplit_once('\\').unwrap_or(("", path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs() -> TrustedDirs {
        TrustedDirs::new(r"C:\Windows", r"C:\Program Files\Roomwright\").unwrap()
    }

    /// What a caller would see for a program started from `path`.
    fn essential_at(path: &str) -> bool {
        let path = paths::tidy(path);
        is_essential(split_name(&path).1, Some(&path), &dirs())
    }

    #[test]
    fn windows_programs_count_where_windows_keeps_them() {
        for path in [
            r"C:\Windows\explorer.exe",
            r"c:\WINDOWS\Explorer.EXE",
            r"C:\Windows\System32\svchost.exe",
            r"C:\Windows\SysWOW64\dllhost.exe",
            r"C:\Windows\System32\Narrator.exe",
            r"C:\Windows\System32\Magnify.exe",
            r"C:\Windows\System32\osk.exe",
            r"C:\Windows\Speech\Common\sapisvr.exe",
            r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\SearchHost.exe",
            r"C:\Program Files\Common Files\microsoft shared\ink\TabTip.exe",
            r"\\?\C:\Windows\System32\csrss.exe",
        ] {
            assert!(essential_at(path), "{path}");
        }
    }

    #[test]
    fn a_game_with_an_essential_name_is_not_essential() {
        for path in [
            r"C:\Users\kid\Desktop\explorer.exe",
            r"C:\Users\kid\Windows\explorer.exe",
            r"D:\Windows\explorer.exe",
            r"D:\Program Files\Common Files\microsoft shared\ink\TabTip.exe",
            r"\\server\Windows\explorer.exe",
            r"C:\explorer.exe",
        ] {
            assert!(!essential_at(path), "{path}");
        }
    }

    #[test]
    fn folders_students_can_write_to_are_not_trusted() {
        for path in [
            r"C:\Windows\Temp\explorer.exe",
            r"C:\Windows\Tasks\svchost.exe",
            r"C:\Windows\tracing\osk.exe",
            r"C:\Windows\System32\Tasks\explorer.exe",
            r"C:\Windows\System32\spool\drivers\color\svchost.exe",
        ] {
            assert!(!essential_at(path), "{path}");
        }
    }

    #[test]
    fn folders_that_only_look_like_the_windows_directory_are_not_trusted() {
        for path in [
            r"C:\Windows.old\explorer.exe",
            r"C:\WindowsX\explorer.exe",
            r"C:\Windows \System32\svchost.exe",
            "C:\\Window\u{17F}\\explorer.exe",
            r"C:\Windows\..\Users\kid\explorer.exe",
            r"C:\Windows\SystemApps\..\Temp\SearchHost.exe",
            r"C:\Windows\SystemAppsX\SearchHost.exe",
            r"C:\Windows\Temp:explorer.exe",
        ] {
            assert!(!essential_at(path), "{path}");
        }
    }

    #[test]
    fn our_programs_count_only_where_we_are_installed() {
        assert!(essential_at(r"C:\Program Files\Roomwright\roomwright-agent.exe"));
        assert!(essential_at(r"C:\Program Files\Roomwright\bin\Roomwright-Service.exe"));
        assert!(!essential_at(r"C:\Users\kid\roomwright-agent.exe"));
        assert!(!essential_at(r"C:\Program Files\RoomwrightX\roomwright-agent.exe"));
        assert!(!essential_at(r"C:\Program Files\Roomwright\..\x\roomwright-agent.exe"));
        assert!(!essential_at(r"C:\Program Files\Roomwright\game.exe"));
        assert!(!essential_at(r"C:\Windows\System32\roomwright-agent.exe"));
    }

    #[test]
    fn other_windows_programs_can_be_blocked() {
        assert!(!essential_at(r"C:\Windows\System32\notepad.exe"));
        assert!(!essential_at(r"C:\Windows\System32\Taskmgr.exe"));
        assert!(!essential_at(r"C:\Windows\System32\cmd.exe"));
    }

    #[test]
    fn the_path_outweighs_the_name() {
        let path = Some(r"C:\Windows\System32\cmd.exe");
        assert!(!is_essential("explorer.exe", path, &dirs()));
    }

    #[test]
    fn without_a_path_the_name_decides() {
        for name in ["System", "Registry", "csrss.exe", "CTFMON.EXE", "roomwright-agent.exe"] {
            assert!(is_essential(name, None, &dirs()), "{name}");
        }
        assert!(!is_essential("game.exe", None, &dirs()));
        assert!(!is_essential("roomwright.exe", None, &dirs()));
    }

    #[test]
    fn trusted_folders_must_be_full_paths() {
        assert!(TrustedDirs::new("", r"C:\Program Files\Roomwright").is_none());
        assert!(TrustedDirs::new(r"C:\Windows", "Roomwright").is_none());
        assert!(TrustedDirs::new(r"C:\Windows", " ").is_none());
    }
}
