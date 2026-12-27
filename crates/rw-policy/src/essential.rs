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
