//! The services of Windows, such as the one that prints, and one of our own.

use std::{
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{
            ERROR_MORE_DATA, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST,
            ERROR_SERVICE_MARKED_FOR_DELETE, ERROR_SERVICE_NOT_ACTIVE, ERROR_TIMEOUT, WIN32_ERROR,
        },
        System::Services::{
            ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, ControlService,
            CreateServiceW, DeleteService, ENUM_SERVICE_STATUSW, EnumDependentServicesW,
            OpenSCManagerW, OpenServiceW, QueryServiceStatus, SC_ACTION, SC_ACTION_RESTART,
            SC_HANDLE, SC_MANAGER_CONNECT, SC_MANAGER_CREATE_SERVICE, SERVICE_ACTIVE,
            SERVICE_AUTO_START, SERVICE_CHANGE_CONFIG, SERVICE_CONFIG, SERVICE_CONFIG_DESCRIPTION,
            SERVICE_CONFIG_FAILURE_ACTIONS, SERVICE_CONFIG_FAILURE_ACTIONS_FLAG,
            SERVICE_CONTROL_STOP, SERVICE_DESCRIPTIONW, SERVICE_ENUMERATE_DEPENDENTS,
            SERVICE_ERROR_NORMAL, SERVICE_FAILURE_ACTIONS_FLAG, SERVICE_FAILURE_ACTIONSW,
            SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_STATUS,
            SERVICE_STATUS_CURRENT_STATE, SERVICE_STOP, SERVICE_STOPPED, SERVICE_WIN32_OWN_PROCESS,
            StartServiceW,
        },
    },
    core::{PCWSTR, PWSTR},
};

use crate::{Doing, WinError, wide};

/// Without this one, nothing can be printed.
pub const PRINTING: &str = "Spooler";

/// A service may need a moment to end what it is doing.
const PATIENCE: Duration = Duration::from_secs(10);
const LOOK_AGAIN: Duration = Duration::from_millis(100);

/// How long Windows waits before it starts a service of ours again, the first time,
/// the second time and from then on.
const START_AGAIN: [Duration; 3] =
    [Duration::from_secs(5), Duration::from_secs(20), Duration::from_secs(60)];
/// After this long without trouble, it counts from the start.
const FORGET_TROUBLE: Duration = Duration::from_secs(24 * 60 * 60);

/// A program that Windows is to run all the time, whoever is signed in.
#[derive(Clone, Copy, Debug)]
pub struct OwnService<'a> {
    pub name: &'a str,
    /// What the list of services calls it.
    pub title: &'a str,
    pub description: &'a str,
    /// The program, in quotation marks, and its arguments.
    pub command: &'a str,
}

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
    fn state(&self) -> windows::core::Result<SERVICE_STATUS_CURRENT_STATE> {
        let mut status = SERVICE_STATUS::default();
        // SAFETY: the handle is open, and `status` outlives the call.
        unsafe { QueryServiceStatus(self.0, &mut status) }?;
        Ok(status.dwCurrentState)
    }

    fn is_stopped(&self) -> windows::core::Result<bool> {
        Ok(self.state()? == SERVICE_STOPPED)
    }

    /// `T` has to be the record that belongs to `what`.
    fn configure<T>(&self, what: SERVICE_CONFIG, record: &T) -> windows::core::Result<()> {
        // SAFETY: the handle is open, and whatever the record points to outlives it.
        unsafe { ChangeServiceConfig2W(self.0, what, Some(std::ptr::from_ref(record).cast())) }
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

/// Starts a service that is there, and waits to see whether it goes on running for
/// `at_least` this long. Returns whether it does.
pub fn start_and_watch(name: &str, at_least: Duration) -> Result<bool, WinError> {
    start(name)?;
    watch(name, at_least)
}

fn watch(name: &str, at_least: Duration) -> Result<bool, WinError> {
    let doing = "watching a service";
    let Some(service) = open(name, SERVICE_QUERY_STATUS).doing(doing)? else { return Ok(false) };
    let deadline = Instant::now() + PATIENCE;
    let mut running_since = None;
    while Instant::now() < deadline {
        match service.state().doing(doing)? {
            SERVICE_RUNNING => {
                let since = *running_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= at_least {
                    return Ok(true);
                }
            }
            SERVICE_STOPPED => return Ok(false),
            _ => {}
        }
        thread::sleep(LOOK_AGAIN);
    }
    Ok(false)
}

/// Has Windows run a service of ours from now on, always when the PC starts and again
/// if it fails. One of the same name is brought up to date. Needs an administrator.
///
/// It doesn't start before [`start`] or the next start of the PC.
pub fn install(service: &OwnService) -> Result<(), WinError> {
    let OwnService { name, title, description, command } = service;
    let (name, title, command) = (wide(name), wide(title), wide(command));
    let (name, title, command) =
        (PCWSTR(name.as_ptr()), PCWSTR(title.as_ptr()), PCWSTR(command.as_ptr()));
    let (kind, start, trouble) =
        (SERVICE_WIN32_OWN_PROCESS, SERVICE_AUTO_START, SERVICE_ERROR_NORMAL);
    // Windows only starts it again for whoever could have started it themselves.
    let rights = SERVICE_CHANGE_CONFIG | SERVICE_START;
    let install = || -> windows::core::Result<()> {
        // SAFETY: every text ends in a zero and outlives the calls, and handles are
        // owned right away. Without an account, a service runs as Windows itself.
        let made = unsafe {
            let list = OpenSCManagerW(None, None, SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
            let list = Handle(list);
            match OpenServiceW(list.0, name, rights) {
                Ok(known) => {
                    let known = Handle(known);
                    ChangeServiceConfigW(
                        known.0, kind, start, trouble, command, None, None, None, None, None, title,
                    )?;
                    known
                }
                Err(error) if error.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => {
                    Handle(CreateServiceW(
                        list.0, name, title, rights, kind, start, trouble, command, None, None,
                        None, None, None,
                    )?)
                }
                Err(error) => return Err(error),
            }
        };
        let mut description = wide(description);
        let description = SERVICE_DESCRIPTIONW { lpDescription: PWSTR(description.as_mut_ptr()) };
        made.configure(SERVICE_CONFIG_DESCRIPTION, &description)?;
        let mut actions = START_AGAIN
            .map(|delay| SC_ACTION { Type: SC_ACTION_RESTART, Delay: delay.as_millis() as u32 });
        let failure = SERVICE_FAILURE_ACTIONSW {
            dwResetPeriod: FORGET_TROUBLE.as_secs() as u32,
            cActions: actions.len() as u32,
            lpsaActions: actions.as_mut_ptr(),
            ..Default::default()
        };
        made.configure(SERVICE_CONFIG_FAILURE_ACTIONS, &failure)?;
        // Also when it says that it failed, and not only when it crashed.
        let always =
            SERVICE_FAILURE_ACTIONS_FLAG { fFailureActionsOnNonCrashFailures: true.into() };
        made.configure(SERVICE_CONFIG_FAILURE_ACTIONS_FLAG, &always)
    };
    install().doing("adding a service")
}

/// Takes a service of ours off the list. It has to be stopped, and one that isn't there
/// is no mistake. Needs an administrator.
pub fn remove(name: &str) -> Result<(), WinError> {
    /// The right to delete anything, which is the same for everything in Windows.
    const DELETE: u32 = 0x1_0000;
    let remove = || -> windows::core::Result<()> {
        let Some(service) = open(name, DELETE)? else { return Ok(()) };
        // SAFETY: the handle is open.
        match unsafe { DeleteService(service.0) } {
            // It goes as soon as nobody looks at it any more.
            Err(error) if error.code() == ERROR_SERVICE_MARKED_FOR_DELETE.to_hresult() => Ok(()),
            removed => removed,
        }
    };
    remove().doing("removing a service")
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
        assert!(watch("RpcSs", Duration::from_millis(1)).unwrap());
        // Everything about networks needs this one.
        let nsi = open("nsi", SERVICE_ENUMERATE_DEPENDENTS).unwrap().unwrap();
        let dependents = nsi.dependents().unwrap();
        assert!(dependents.iter().any(|name| name == "Dhcp"), "{dependents:?}");
    }

    #[test]
    fn what_isnt_there_neither_starts_nor_stops() {
        start("RoomwrightHasNoSuchService").unwrap();
        assert!(stop("RoomwrightHasNoSuchService").unwrap().is_empty());
        assert!(!start_and_watch("RoomwrightHasNoSuchService", Duration::ZERO).unwrap());
        remove("RoomwrightHasNoSuchService").unwrap();
    }
}
