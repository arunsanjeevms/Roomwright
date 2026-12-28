//! What concerns the signed-in user's desktop: showing it, its screensaver,
//! locking it and signing out.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use windows::{
    Win32::{
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW},
            Shutdown::{
                EWX_FORCE, EWX_FORCEIFHUNG, EWX_LOGOFF, ExitWindowsEx, LockWorkStation,
                SHTDN_REASON_FLAG_PLANNED, SHTDN_REASON_MAJOR_OTHER,
            },
        },
        UI::{
            Shell::{IShellDispatch, Shell},
            WindowsAndMessaging::{
                SPI_GETSCREENSAVERRUNNING, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
                SystemParametersInfoW,
            },
        },
    },
    core::{BOOL, PCWSTR, w},
};

use crate::{Doing, WinError, dialogs::Com, running, wide};

/// Every message is the end of a sentence about this PC.
#[derive(Debug, thiserror::Error)]
pub enum ScreensaverError {
    #[error("no screensaver can be found here")]
    Missing,
    #[error("the screensaver doesn't start: {0}")]
    Broken(std::io::Error),
    #[error(transparent)]
    Windows(#[from] WinError),
}

/// Minimises every window, as the far end of the taskbar does.
pub fn show() -> Result<(), WinError> {
    let _com = Com::start()?;
    // SAFETY: COM is running on this thread.
    let minimise = || unsafe {
        let shell: IShellDispatch = CoCreateInstance(&Shell, None, CLSCTX_INPROC_SERVER)?;
        shell.MinimizeAll()
    };
    minimise().doing("showing the desktop")
}

/// Shows the lock screen. Everything stays open behind it.
pub fn lock() -> Result<(), WinError> {
    // SAFETY: takes no arguments.
    unsafe { LockWorkStation() }.doing("locking the PC")
}

/// Signs the user out. Unless it is forced, programs may ask whether to save, and
/// so hold it up.
pub fn sign_out(force: bool) -> Result<(), WinError> {
    // A program that has stopped answering can't ask anything.
    let how = EWX_LOGOFF | if force { EWX_FORCE } else { EWX_FORCEIFHUNG };
    let reason = SHTDN_REASON_MAJOR_OTHER | SHTDN_REASON_FLAG_PLANNED;
    // SAFETY: takes only numbers.
    unsafe { ExitWindowsEx(how, reason) }.doing("signing out")
}

pub fn is_screensaver_running() -> bool {
    let mut running = BOOL::default();
    // SAFETY: Windows writes one BOOL.
    let known = unsafe {
        let place = Some((&raw mut running).cast());
        let nothing = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        SystemParametersInfoW(SPI_GETSCREENSAVERRUNNING, 0, place, nothing)
    };
    known.is_ok() && running.as_bool() || !savers().is_empty()
}

/// Starts the screensaver that this user has chosen, or a black one. Moving the
/// mouse ends it, as always.
pub fn start_screensaver() -> Result<(), ScreensaverError> {
    if is_screensaver_running() {
        return Ok(());
    }
    let screensaver = screensaver().ok_or(ScreensaverError::Missing)?;
    Command::new(screensaver).arg("/s").spawn().map_err(ScreensaverError::Broken)?;
    Ok(())
}

/// Ends the screensaver, whoever has started it. If the user wants to sign in
/// after it, the lock screen follows.
pub fn stop_screensaver() -> Result<(), ScreensaverError> {
    for process in savers() {
        running::end(process).doing("ending the screensaver")?;
    }
    Ok(())
}

/// The screensavers that are running. A program is one if its name ends that way.
fn savers() -> Vec<u32> {
    let running = running::processes().unwrap_or_default().into_iter();
    running.filter(|(_, file)| is_screensaver(file)).map(|(process, _)| process).collect()
}

fn is_screensaver(file: &str) -> bool {
    Path::new(file).extension().is_some_and(|kind| kind.eq_ignore_ascii_case("scr"))
}

fn screensaver() -> Option<PathBuf> {
    let black = || {
        let windows = std::env::var_os("SystemRoot")?;
        Some(Path::new(&windows).join(r"System32\scrnsave.scr"))
    };
    let is_there = |path: &PathBuf| is_screensaver(&path.to_string_lossy()) && path.is_file();
    chosen_screensaver().filter(is_there).or_else(|| black().filter(is_there))
}

fn chosen_screensaver() -> Option<PathBuf> {
    let (key, name) = (wide(r"Control Panel\Desktop"), w!("SCRNSAVE.EXE"));
    let mut buffer = vec![0u16; 1024];
    let mut bytes = (buffer.len() * 2) as u32;
    // SAFETY: both texts end in a zero, and `bytes` says how long the buffer is.
    unsafe {
        let place = Some(buffer.as_mut_ptr().cast());
        let key = PCWSTR(key.as_ptr());
        let kind = RRF_RT_REG_SZ;
        RegGetValueW(HKEY_CURRENT_USER, key, name, kind, None, place, Some(&mut bytes))
    }
    .ok()
    .ok()?;
    // The length includes the zero at the end.
    let path = String::from_utf16_lossy(&buffer[..(bytes as usize / 2).saturating_sub(1)]);
    (!path.is_empty()).then(|| path.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This only looks. Nothing here may get in the way of whoever sits at this PC.
    #[test]
    fn every_pc_has_a_screensaver() {
        let screensaver = screensaver().unwrap();
        assert!(screensaver.is_file(), "{}", screensaver.display());
        let _ = is_screensaver_running();
    }

    #[test]
    fn screensavers_are_known_by_the_end_of_their_name() {
        assert!(is_screensaver("Bubbles.SCR") && is_screensaver(r"C:\Windows\System32\a.scr"));
        assert!(!is_screensaver("scr") && !is_screensaver("scr.exe") && !is_screensaver(""));
    }
}
