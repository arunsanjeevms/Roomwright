//! Runs a program as a Windows service.

use std::{
    ffi::c_void,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicPtr, Ordering},
        mpsc,
    },
};

use windows::{
    Win32::{
        Foundation::{ERROR_CALL_NOT_IMPLEMENTED, NO_ERROR},
        System::Services::{
            RegisterServiceCtrlHandlerExW, SERVICE_ACCEPT_SESSIONCHANGE, SERVICE_ACCEPT_SHUTDOWN,
            SERVICE_ACCEPT_STOP, SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SESSIONCHANGE,
            SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_START_PENDING,
            SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_HANDLE,
            SERVICE_STOP_PENDING, SERVICE_STOPPED, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
            SetServiceStatus, StartServiceCtrlDispatcherW,
        },
    },
    core::PWSTR,
};

use crate::{Doing, WinError, wide};

/// What Windows tells a service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceEvent {
    /// Finish now. Windows waits only a few seconds.
    Stop,
    /// Someone signed in or out, or switched to another account.
    SessionChanged,
}

type Work = Box<dyn FnOnce(mpsc::Receiver<ServiceEvent>) -> Result<(), String> + Send>;

struct Running {
    name: Vec<u16>,
    work: Mutex<Option<Work>>,
}

/// Windows calls back without saying for whom, so this has to be global.
static RUNNING: OnceLock<Running> = OnceLock::new();
static STATUS: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

/// Hands this program over to Windows and does `work` until it returns. Fails at
/// once if the program wasn't started as a service. It can be used only once.
pub fn run(
    name: &str,
    work: impl FnOnce(mpsc::Receiver<ServiceEvent>) -> Result<(), String> + Send + 'static,
) -> Result<(), WinError> {
    let work: Work = Box::new(work);
    let running =
        RUNNING.get_or_init(|| Running { name: wide(name), work: Mutex::new(Some(work)) });
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: PWSTR(running.name.as_ptr().cast_mut()),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: the table ends with an empty entry, and the name lives for as long
    // as the program does.
    unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }.doing("starting as a service")
}

unsafe extern "system" fn service_main(_: u32, _: *mut PWSTR) {
    let Some(running) = RUNNING.get() else { return };
    let (send, events) = mpsc::channel();
    // The handler gets the sender as its context. It is never freed, because
    // Windows may still call the handler while the service stops.
    let context = Box::into_raw(Box::new(send));
    // SAFETY: the name ends in a zero, and `context` is never freed.
    let handle = unsafe {
        RegisterServiceCtrlHandlerExW(
            windows::core::PCWSTR(running.name.as_ptr()),
            Some(on_control),
            Some(context.cast_const().cast()),
        )
    };
    let Ok(handle) = handle else { return };
    STATUS.store(handle.0, Ordering::Release);
    report(SERVICE_START_PENDING, 0);
    let work = running.work.lock().ok().and_then(|mut work| work.take());
    report(SERVICE_RUNNING, 0);
    let result = match work {
        Some(work) => work(events),
        None => Err("the service was started twice".to_owned()),
    };
    if let Err(problem) = &result {
        tracing::error!(problem, "the service stopped");
    }
    report(SERVICE_STOPPED, u32::from(result.is_err()));
}

fn report(state: SERVICE_STATUS_CURRENT_STATE, exit_code: u32) {
    let accepted = if state == SERVICE_RUNNING {
        SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE
    } else {
        0
    };
    let waiting = state == SERVICE_START_PENDING || state == SERVICE_STOP_PENDING;
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: accepted,
        dwWin32ExitCode: exit_code,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: if waiting { 8000 } else { 0 },
    };
    let handle = SERVICE_STATUS_HANDLE(STATUS.load(Ordering::Acquire));
    // SAFETY: Windows checks the handle, and `status` outlives the call.
    if let Err(error) = unsafe { SetServiceStatus(handle, &status) } {
        tracing::warn!(%error, "Windows did not take the service's state");
    }
}

unsafe extern "system" fn on_control(
    control: u32,
    _: u32,
    _: *mut c_void,
    context: *mut c_void,
) -> u32 {
    // SAFETY: `context` is the sender that `service_main` left for this.
    let events = unsafe { &*context.cast_const().cast::<mpsc::Sender<ServiceEvent>>() };
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            report(SERVICE_STOP_PENDING, 0);
            let _ = events.send(ServiceEvent::Stop);
        }
        SERVICE_CONTROL_SESSIONCHANGE => {
            let _ = events.send(ServiceEvent::SessionChanged);
        }
        SERVICE_CONTROL_INTERROGATE => {}
        _ => return ERROR_CALL_NOT_IMPLEMENTED.0,
    }
    NO_ERROR.0
}
