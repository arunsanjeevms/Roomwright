//! Lists the monitors the way they are arranged on the desktop.

use rw_proto::MonitorInfo;
use windows::{
    Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::Gdi::{
            EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
        },
    },
    core::{BOOL, Result},
};

/// `MONITORINFOF_PRIMARY`, which the `windows` crate leaves out.
const PRIMARY: u32 = 1;

/// The primary monitor comes first, then the others from left to right.
pub fn list() -> Result<Vec<MonitorInfo>> {
    let mut monitors: Vec<MonitorInfo> = Vec::new();
    let list = LPARAM(&raw mut monitors as isize);
    // SAFETY: Windows passes `list` on to `add`, and only during this call.
    unsafe { EnumDisplayMonitors(None, None, Some(add), list).ok()? };
    monitors.sort_by_key(|monitor| (!monitor.primary, monitor.left, monitor.top));
    Ok(monitors)
}

/// Reads a device name, such as `\\.\DISPLAY1`, without the part that never
/// changes.
pub fn device_name(wide: &[u16]) -> String {
    super::text(wide).trim_start_matches(r"\\.\").to_owned()
}

unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
    // SAFETY: `list` holds the pointer that the function `list` passed, and that
    // function is waiting for the enumeration to end.
    let monitors = unsafe { &mut *(list.0 as *mut Vec<MonitorInfo>) };
    monitors.extend(describe(monitor));
    true.into()
}
