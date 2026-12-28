//! Switches this PC off, restarts it or sends it to sleep.

use windows::{
    Win32::{
        Foundation::{
            ERROR_NOT_READY, ERROR_SHUTDOWN_IN_PROGRESS, ERROR_SHUTDOWN_USERS_LOGGED_ON,
            WIN32_ERROR,
        },
        Security::SE_SHUTDOWN_NAME,
        System::{
            Power::{
                CallNtPowerInformation, SYSTEM_POWER_CAPABILITIES, SetSuspendState,
                SystemPowerCapabilities,
            },
            Shutdown::{
                InitiateSystemShutdownExW, SHTDN_REASON_FLAG_PLANNED, SHTDN_REASON_MAJOR_OTHER,
            },
        },
    },
    core::PCWSTR,
};

use crate::{Doing, WinError, accounts::claim};

/// Every message is the end of a sentence about this PC.
#[derive(Debug, thiserror::Error)]
pub enum PowerError {
    #[error("this PC can't sleep")]
    CantSleep,
    #[error("hibernating is switched off on this PC")]
    CantHibernate,
    #[error("someone else is still signed in to this PC")]
    OthersSignedIn,
    #[error("Windows is still starting")]
    StillStarting,
    #[error(transparent)]
    Windows(#[from] WinError),
}

/// What this PC can do besides being on or off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Abilities {
    pub sleep: bool,
    pub hibernate: bool,
}

pub fn abilities() -> Result<Abilities, WinError> {
    let mut known = SYSTEM_POWER_CAPABILITIES::default();
    // SAFETY: `known` has the size that is passed.
    unsafe {
        let size = size_of_val(&known) as u32;
        let place = (&raw mut known).cast();
        CallNtPowerInformation(SystemPowerCapabilities, None, 0, Some(place), size).ok()
    }
    .doing("asking what this PC can do")?;
    Ok(Abilities {
        // Newer laptops have a sleep of their own, in which they stay connected.
        sleep: [known.SystemS1, known.SystemS2, known.SystemS3, known.AoAc].contains(&1),
        hibernate: known.SystemS4 != 0 && known.HiberFilePresent != 0,
    })
}

/// Switches the PC off, or restarts it. Unless it is forced, programs may ask the
/// person here whether to save, and so hold it up.
pub fn shut_down(restart: bool, force: bool) -> Result<(), PowerError> {
    allow()?;
    let reason = SHTDN_REASON_MAJOR_OTHER | SHTDN_REASON_FLAG_PLANNED;
    let nothing = PCWSTR::null();
    // This doesn't leave Windows half asleep on the disk for a faster start, as the
    // Start menu does. Many PCs could not be woken over the network from that.
    // SAFETY: both missing texts are allowed.
    let result = unsafe { InitiateSystemShutdownExW(nothing, nothing, 0, force, restart, reason) };
    let Err(error) = result else { return Ok(()) };
    match WIN32_ERROR::from_error(&error) {
        Some(ERROR_SHUTDOWN_IN_PROGRESS) => Ok(()),
        Some(ERROR_SHUTDOWN_USERS_LOGGED_ON) => Err(PowerError::OthersSignedIn),
        Some(ERROR_NOT_READY) => Err(PowerError::StillStarting),
        _ => Err(WinError { doing: "switching the PC off", source: error }.into()),
    }
}

/// Sends the PC to sleep, or hibernates it. It returns once the PC is awake again.
pub fn rest(hibernate: bool) -> Result<(), PowerError> {
    let abilities = abilities()?;
    if hibernate && !abilities.hibernate {
        return Err(PowerError::CantHibernate);
    }
    if !hibernate && !abilities.sleep {
        return Err(PowerError::CantSleep);
    }
    allow()?;
    // Windows has ignored the second one for a long time. The third keeps the PC
    // ready to be woken.
    // SAFETY: takes only numbers.
    let done = unsafe { SetSuspendState(hibernate.into(), 0, 0) };
    if done == 0 {
        Err(windows::core::Error::from_thread()).doing("sending the PC to sleep")?;
    }
    Ok(())
}

fn allow() -> Result<(), WinError> {
    claim(SE_SHUTDOWN_NAME, "asking to switch the PC off")
}

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::ERROR_NOT_ALL_ASSIGNED;

    use super::*;

    /// This only looks. Nothing here may switch off the PC that runs the tests.
    #[test]
    fn abilities_can_be_read() {
        let first = abilities().unwrap();
        assert_eq!(abilities().unwrap(), first);
    }

    /// Having the right changes nothing by itself. A user whom the school doesn't
    /// let switch the PC off is told so.
    #[test]
    fn the_right_to_switch_off_can_be_asked_for() {
        if let Err(error) = allow() {
            assert_eq!(WIN32_ERROR::from_error(&error.source), Some(ERROR_NOT_ALL_ASSIGNED));
        }
    }
}
