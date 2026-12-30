//! Puts Roomwright's own windows where they belong.

use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{
        GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
        MonitorFromPoint, MonitorFromRect,
    },
    System::Threading::GetCurrentProcessId,
    UI::{
        HiDpi::{AdjustWindowRectExForDpi, GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::{
            GWL_EXSTYLE, GetCursorPos, GetForegroundWindow, GetWindowDisplayAffinity,
            GetWindowLongPtrW, GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowDisplayAffinity,
            SetWindowLongPtrW, SetWindowPos, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_EX_STYLE,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW, WindowFromPoint,
        },
    },
};

use crate::{Doing, WinError};

/// Position and size in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// Puts a window on top of all others, without taking the keyboard away from
/// what someone is typing in and without a button on the taskbar.
///
/// `window` is the number Windows gave it. One that is gone gives an error.
pub fn on_top(window: isize, area: Area) -> Result<(), WinError> {
    let window = HWND(window as *mut _);
    // SAFETY: Windows checks the handle, and no memory is passed.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let quiet = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0 as isize;
        if style & quiet != quiet {
            SetWindowLongPtrW(window, GWL_EXSTYLE, style | quiet);
        }
        let Area { left, top, width, height } = area;
        let how = SWP_NOACTIVATE | SWP_SHOWWINDOW;
        SetWindowPos(window, Some(HWND_TOPMOST), left, top, width, height, how)
            .doing("placing a window")
    }
}

/// Brings a window in front of all others where it is, without taking the keyboard
/// away from what someone is typing in. It remains one that can be used like any
/// other. If it doesn't `stay`, whatever is clicked next comes in front of it.
pub fn in_front(window: isize, stay: bool) -> Result<(), WinError> {
    let window = HWND(window as *mut _);
    let how = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
    // SAFETY: Windows checks the handle, and no memory is passed.
    unsafe {
        SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, how).doing("raising a window")?;
        if !stay {
            SetWindowPos(window, Some(HWND_NOTOPMOST), 0, 0, 0, 0, how)
                .doing("raising a window")?;
        }
    }
    Ok(())
}

/// Leaves one of this program's windows out of every picture that is taken of the
/// screen, by any program, or lets it be in them again. People still see it.
pub fn leave_out_of_pictures(window: isize, out: bool) -> Result<(), WinError> {
    // Windows draws the window anew even if nothing changes.
    if is_left_out_of_pictures(window)? == out {
        return Ok(());
    }
    let wanted = if out { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
    // SAFETY: Windows checks the handle, and no memory is passed.
    unsafe { SetWindowDisplayAffinity(HWND(window as *mut _), wanted) }
        .doing("keeping a window out of pictures")
}

pub fn is_left_out_of_pictures(window: isize) -> Result<bool, WinError> {
    let mut now = 0;
    // SAFETY: Windows checks the handle, and `now` lives until the call returns.
    unsafe { GetWindowDisplayAffinity(HWND(window as *mut _), &mut now) }
        .doing("reading how a window is captured")?;
    Ok(now == WDA_EXCLUDEFROMCAPTURE.0)
}

/// Whether a click at this place on the desktop would go to a window of this
/// program.
pub fn is_own_at((x, y): (i32, i32)) -> bool {
    // SAFETY: takes no pointers.
    is_own(unsafe { WindowFromPoint(POINT { x, y }) })
}

/// Whether the wheel would turn something in a window of this program.
pub fn is_own_under_pointer() -> bool {
    let mut pointer = POINT::default();
    // SAFETY: the pointer is to a local value of the right size.
    let known = unsafe { GetCursorPos(&mut pointer) };
    known.is_ok() && is_own_at((pointer.x, pointer.y))
}

/// Whether keys go to a window of this program.
pub fn is_own_in_front() -> bool {
    // SAFETY: takes no pointers.
    is_own(unsafe { GetForegroundWindow() })
}

fn is_own(window: HWND) -> bool {
    let mut process = 0;
    // SAFETY: Windows checks the handle, and `process` lives until the call returns.
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut process));
        process == GetCurrentProcessId()
    }
}

/// Where a window opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opening {
    /// The outer corner, and the size without the frame.
    pub area: Area,
    /// There is too little room for it, so it is better off with all of it.
    pub maximised: bool,
}

/// Finds a place for a window with a menu, so that all of it can be seen. Left to
/// itself, Windows opens windows partly below the edge of the screen.
///
/// It goes where it was `before`, or else to the middle of the monitor with the
/// mouse pointer. `usual` is its size in logical pixels. Both are without the frame.
pub fn opening(usual: (f32, f32), before: Option<Area>) -> Result<Opening, WinError> {
    let before = before.filter(|area| area.width > 0 && area.height > 0);
    let mut pointer = POINT::default();
    // SAFETY: all pointers are to local values of the right size, and Windows
    // checks the monitor.
    unsafe {
        let monitor = match before {
            Some(before) => MonitorFromRect(&rect(before), MONITOR_DEFAULTTONEAREST),
            None => {
                // Without a pointer the main monitor will do.
                let _ = GetCursorPos(&mut pointer);
                MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST)
            }
        };
        let room = work_area(monitor)?;
        let (mut dpi, mut same) = (96, 96);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same)
            .doing("reading a monitor's scale")?;
        let mut frame = RECT::default();
        AdjustWindowRectExForDpi(&mut frame, WS_OVERLAPPEDWINDOW, true, WINDOW_EX_STYLE(0), dpi)
            .doing("measuring a window's frame")?;
        let frame = (frame.right - frame.left, frame.bottom - frame.top);
        let scaled = |size: f32| (size * dpi as f32 / 96.0).round() as i32;
        Ok(settle(room, frame, (scaled(usual.0), scaled(usual.1)), before))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// Where a small window of this size is least in the way: in one of the lower corners of
/// the main monitor, above the taskbar.
pub fn corner(size: (i32, i32), side: Side) -> Result<Area, WinError> {
    let (mut dpi, mut same) = (96, 96);
    // SAFETY: the pointers are to local values, and Windows checks the monitor.
    unsafe {
        let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same)
            .doing("reading a monitor's scale")?;
        Ok(in_corner(work_area(monitor)?, size, (12 * dpi / 96) as i32, side))
    }
}

fn in_corner(room: Area, (width, height): (i32, i32), gap: i32, side: Side) -> Area {
    let left = room.left
        + match side {
            Side::Left => gap,
            Side::Right => (room.width - width - gap).max(0),
        };
    let top = room.top + (room.height - height - gap).max(0);
    Area { left, top, width, height }
}

/// The part of a monitor that the taskbar leaves free.
fn work_area(monitor: HMONITOR) -> Result<Area, WinError> {
    let mut info =
        MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..MONITORINFO::default() };
    // SAFETY: the structure says how large it is, and Windows checks the monitor.
    unsafe { GetMonitorInfoW(monitor, &mut info) }.ok().doing("measuring a monitor")?;
    let RECT { left, top, right, bottom } = info.rcWork;
    Ok(Area { left, top, width: right - left, height: bottom - top })
}

fn rect(area: Area) -> RECT {
    let Area { left, top, width, height } = area;
    RECT { left, top, right: left + width, bottom: top + height }
}

fn settle(room: Area, frame: (i32, i32), usual: (i32, i32), before: Option<Area>) -> Opening {
    // Windows counts an invisible border as part of the frame.
    let border = frame.0 / 2;
    if let Some(area) = before
        && area.left >= room.left - border
        && area.top >= room.top
        && area.left + area.width + frame.0 <= room.left + room.width + border
        && area.top + area.height + frame.1 <= room.top + room.height + border
    {
        return Opening { area, maximised: false };
    }
    let wanted = before.map_or(usual, |area| (area.width, area.height));
    let most = (room.width - frame.0, room.height - frame.1);
    let maximised = wanted.0 > most.0 || wanted.1 > most.1;
    // What it shrinks to when it stops being maximised still has to fit.
    let fitting =
        |wanted: i32, most: i32| if maximised { wanted.min(most * 9 / 10) } else { wanted };
    let (width, height) = (fitting(wanted.0, most.0), fitting(wanted.1, most.1));
    let left = room.left + (room.width - width - frame.0) / 2;
    let top = room.top + (room.height - height - frame.1) / 2;
    Opening { area: Area { left, top, width, height }, maximised }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Area = Area { left: 0, top: 0, width: 1920, height: 1140 };
    const FRAME: (i32, i32) = (18, 72);
    const USUAL: (i32, i32) = (1600, 1000);

    #[test]
    fn a_new_window_opens_in_the_middle() {
        let opening = settle(ROOM, FRAME, USUAL, None);
        let area = Area { left: 151, top: 34, width: 1600, height: 1000 };
        assert_eq!(opening, Opening { area, maximised: false });
        // On a second monitor, left of the first.
        let second = Area { left: -1920, top: 200, ..ROOM };
        assert_eq!(settle(second, FRAME, USUAL, None).area, Area { left: -1769, top: 234, ..area });
    }

    #[test]
    fn a_small_window_goes_to_the_corner_above_the_taskbar() {
        let place = in_corner(ROOM, (380, 100), 12, Side::Right);
        assert_eq!(place, Area { left: 1528, top: 1028, width: 380, height: 100 });
        // What is too large for a tiny monitor at least begins on it.
        let tiny = Area { left: 100, top: 50, width: 300, height: 80 };
        let squeezed = in_corner(tiny, (380, 100), 12, Side::Right);
        assert_eq!(squeezed, Area { left: 100, top: 50, ..place });
        let other = in_corner(ROOM, (380, 100), 12, Side::Left);
        assert_eq!(other, Area { left: ROOM.left + 12, ..place });
        let real = corner((380, 100), Side::Right).unwrap();
        assert_eq!((real.width, real.height), (380, 100));
    }

    #[test]
    fn a_window_that_does_not_fit_is_maximised() {
        let small = Area { left: 0, top: 0, width: 1366, height: 728 };
        let opening = settle(small, FRAME, USUAL, None);
        assert!(opening.maximised);
        let Area { left, top, width, height } = opening.area;
        assert!(left >= 0 && top >= 0 && width > 1000 && height > 500);
        assert!(left + width + FRAME.0 <= small.width && top + height + FRAME.1 <= small.height);
    }

    #[test]
    fn a_window_comes_back_where_it_was_if_all_of_it_can_be_seen() {
        let before = Area { left: 400, top: 20, width: 1200, height: 900 };
        assert_eq!(settle(ROOM, FRAME, USUAL, Some(before)).area, before);
        // Snapped to the left half, with the invisible border beyond the edge.
        let snapped = Area { left: -9, top: 0, width: 960, height: 1077 };
        assert_eq!(settle(ROOM, FRAME, USUAL, Some(snapped)).area, snapped);

        // Partly below the edge, or on a monitor that is gone: same size, in the middle.
        for (left, top) in [(256, 400), (2500, 30)] {
            let opening = settle(ROOM, FRAME, USUAL, Some(Area { left, top, ..before }));
            assert_eq!(opening.area, Area { left: 351, top: 84, ..before });
            assert!(!opening.maximised);
        }
    }

    #[test]
    fn a_window_that_is_gone_is_an_error_and_not_ours() {
        assert!(leave_out_of_pictures(0, true).is_err());
        assert!(!is_own(HWND::default()));
        // Far beyond every monitor.
        assert!(!is_own_at((i32::MIN, i32::MIN)));
    }

    #[test]
    fn there_is_a_place_on_this_pc_whatever_the_settings_say() {
        let usual = opening((800.0, 500.0), None).unwrap();
        assert!(usual.area.width > 0 && usual.area.height > 0);
        let nothing = Some(Area { left: 60, top: 60, width: 0, height: 0 });
        assert_eq!(opening((800.0, 500.0), nothing).unwrap(), usual);
        let far_away = Some(Area { left: 90_000, top: 90_000, width: 400, height: 300 });
        assert!(opening((800.0, 500.0), far_away).unwrap().area.left < 90_000);
    }
}
