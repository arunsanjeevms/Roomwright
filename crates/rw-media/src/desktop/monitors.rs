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

/// Returns `None` for a monitor that has just been unplugged.
fn describe(monitor: HMONITOR) -> Option<MonitorInfo> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `cbSize` tells Windows that this is the longer kind of structure.
    let found = unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) };
    let RECT { left, top, right, bottom } = info.monitorInfo.rcMonitor;
    (found.as_bool() && right > left && bottom > top).then(|| MonitorInfo {
        name: device_name(&info.szDevice),
        left,
        top,
        width: right.abs_diff(left),
        height: bottom.abs_diff(top),
        primary: info.monitorInfo.dwFlags & PRIMARY != 0,
    })
}
