//! The other services of Windows, such as the one that prints.

use std::{
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{
            ERROR_MORE_DATA, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST,
            ERROR_SERVICE_NOT_ACTIVE, ERROR_TIMEOUT, WIN32_ERROR,
        },
        System::Services::{
            CloseServiceHandle, ControlService, ENUM_SERVICE_STATUSW, EnumDependentServicesW,
            OpenSCManagerW, OpenServiceW, QueryServiceStatus, SC_HANDLE, SC_MANAGER_CONNECT,
            SERVICE_ACTIVE, SERVICE_CONTROL_STOP, SERVICE_ENUMERATE_DEPENDENTS,
            SERVICE_QUERY_STATUS, SERVICE_START, SERVICE_STATUS, SERVICE_STOP, SERVICE_STOPPED,
            StartServiceW,
        },
    },
    core::PCWSTR,
};

use crate::{Doing, WinError, wide};

/// Without this one, nothing can be printed.
pub const PRINTING: &str = "Spooler";

/// A service may need a moment to end what it is doing.
const PATIENCE: Duration = Duration::from_secs(10);
const LOOK_AGAIN: Duration = Duration::from_millis(100);

struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and open.
        unsafe { _ = CloseServiceHandle(self.0) };
    }
}

/// `None` if this PC has no such service.
fn open(name: &str, rights: u32) -> windows::core::Result<Option<Handle>> {
    let name = wide(name);
    // SAFETY: both handles are owned right away, and the name ends in a zero.
    unsafe {
        let list = OpenSCManagerW(None, None, SC_MANAGER_CONNECT)?;
        let list = Handle(list);
        match OpenServiceW(list.0, PCWSTR(name.as_ptr()), rights) {
            Ok(service) => Ok(Some(Handle(service))),
            Err(error) if error.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl Handle {
    fn is_stopped(&self) -> windows::core::Result<bool> {
        let mut status = SERVICE_STATUS::default();
        // SAFETY: the handle is open, and `status` outlives the call.
        unsafe { QueryServiceStatus(self.0, &mut status) }?;
        Ok(status.dwCurrentState == SERVICE_STOPPED)
    }

    /// Asks the service to stop and waits until it has.
    fn stop(&self) -> windows::core::Result<()> {
        let mut status = SERVICE_STATUS::default();
        // SAFETY: as above.
        match unsafe { ControlService(self.0, SERVICE_CONTROL_STOP, &mut status) } {
            Err(error) if error.code() == ERROR_SERVICE_NOT_ACTIVE.to_hresult() => return Ok(()),
            asked => asked?,
        }
        let deadline = Instant::now() + PATIENCE;
        while !self.is_stopped()? {
            if Instant::now() >= deadline {
                return Err(ERROR_TIMEOUT.into());
            }
            thread::sleep(LOOK_AGAIN);
        }
        Ok(())
    }

    /// The running services that can't go on without this one, in the order in which
    /// they have to stop.
    fn dependents(&self) -> windows::core::Result<Vec<String>> {
        let mut room = 0;
        loop {
            // Whole records keep the buffer aligned.
            let count = (room as usize).div_ceil(size_of::<ENUM_SERVICE_STATUSW>());
            let mut buffer = vec![ENUM_SERVICE_STATUSW::default(); count];
            let size = (count * size_of::<ENUM_SERVICE_STATUSW>()) as u32;
            let (mut needed, mut found) = (0, 0);
            // SAFETY: Windows knows how much room there is. The names are in the same
            // buffer and copied before it goes away.
            unsafe {
                let place = (count > 0).then_some(buffer.as_mut_ptr());
                let (needed, found_place) = (&mut needed, &mut found);
                let state = SERVICE_ACTIVE;
                match EnumDependentServicesW(self.0, state, place, size, needed, found_place) {
                    Err(error) if WIN32_ERROR::from_error(&error) == Some(ERROR_MORE_DATA) => {
                        room = *needed;
                    }
                    Err(error) => return Err(error),
                    Ok(()) => {
                        let services = &buffer[..found as usize];
                        let names = services.iter().map(|service| service.lpServiceName);
                        return names.map(|name| Ok(name.to_string()?)).collect();
                    }
                }
            }
        }
    }
}

/// Whether a service is running, or is just about to. One that this PC doesn't have
/// isn't.
pub fn is_running(name: &str) -> Result<bool, WinError> {
    let ask = || open(name, SERVICE_QUERY_STATUS)?.map_or(Ok(true), |it| it.is_stopped());
    ask().map(|is_stopped| !is_stopped).doing("asking about a service")
}

/// Stops a service and those that need it. Returns the ones that were running, in the
/// order in which they have to be started again.
pub fn stop(name: &str) -> Result<Vec<String>, WinError> {
    let rights = SERVICE_STOP | SERVICE_QUERY_STATUS | SERVICE_ENUMERATE_DEPENDENTS;
    let stop = || -> windows::core::Result<Vec<String>> {
        let Some(service) = open(name, rights)? else { return Ok(Vec::new()) };
        if service.is_stopped()? {
            return Ok(Vec::new());
        }
        let mut stopped = service.dependents()?;
        for dependent in &stopped {
            if let Some(dependent) = open(dependent, SERVICE_STOP | SERVICE_QUERY_STATUS)? {
                dependent.stop()?;
            }
        }
        service.stop()?;
        stopped.push(name.to_owned());
        stopped.reverse();
        Ok(stopped)
    };
    stop().doing("stopping a service")
}

/// Starts a service. One that runs already, or that this PC doesn't have, is no
/// mistake.
pub fn start(name: &str) -> Result<(), WinError> {
    let start = || -> windows::core::Result<()> {
        let Some(service) = open(name, SERVICE_START)? else { return Ok(()) };
        // SAFETY: the handle is open.
        match unsafe { StartServiceW(service.0, None) } {
            Err(error) if error.code() == ERROR_SERVICE_ALREADY_RUNNING.to_hresult() => Ok(()),
            started => started,
        }
    };
    start().doing("starting a service")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// These only look. Nothing here may stop a service of the PC that runs the tests.
    #[test]
    fn services_can_be_asked_about() {
        // Without this one there is no Windows.
        assert!(is_running("RpcSs").unwrap());
        assert!(!is_running("RoomwrightHasNoSuchService").unwrap());
        is_running(PRINTING).unwrap();
        // Everything about networks needs this one.
        let nsi = open("nsi", SERVICE_ENUMERATE_DEPENDENTS).unwrap().unwrap();
        let dependents = nsi.dependents().unwrap();
        assert!(dependents.iter().any(|name| name == "Dhcp"), "{dependents:?}");
    }

    #[test]
    fn what_isnt_there_neither_starts_nor_stops() {
        start("RoomwrightHasNoSuchService").unwrap();
        assert!(stop("RoomwrightHasNoSuchService").unwrap().is_empty());
    }
}
