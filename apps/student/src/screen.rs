//! Puts the student's windows on the real monitors.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rw_media::monitors;
use rw_win::place::{Area, on_top};
use slint::{ComponentHandle, Window};

use crate::{
    Placement,
    ui::{BannerWindow, EyesUpWindow},
};

pub struct RealScreen {
    /// During practice the covers stay small, so that the PC can still be used.
    pub careful: bool,
}

impl Placement for RealScreen {
    fn monitors(&self) -> usize {
        if self.careful { 1 } else { monitors().map_or(1, |monitors| monitors.len()) }
    }

    fn banner(&self, window: &BannerWindow) {
        let Ok(monitors) = monitors() else { return };
        // The main one comes first.
        let Some(main) = monitors.first() else { return };
        let size = window.window().size();
        let area = Area {
            left: main.left + (main.width as i32 - size.width as i32) / 2,
            top: main.top,
            width: size.width as i32,
            height: size.height as i32,
        };
        place(window.window(), area);
    }

    fn cover(&self, window: &EyesUpWindow, monitor: usize) {
        let Ok(monitors) = monitors() else { return };
        let Some(monitor) = monitors.get(monitor) else {
            return;
        };
        let area = Area {
            left: monitor.left,
            top: monitor.top,
            width: monitor.width as i32,
            height: monitor.height as i32,
        };
        let small = Area { left: area.left + 60, top: area.top + 120, width: 640, height: 360 };
        place(window.window(), if self.careful { small } else { area });
    }
}

fn place(window: &Window, area: Area) {
    // A window that has only just been opened doesn't have a handle yet. It is
    // placed the next time.
    let handle = window.window_handle();
    let Ok(handle) = handle.window_handle() else {
        return;
    };
    if let RawWindowHandle::Win32(handle) = handle.as_raw()
        && let Err(error) = on_top(handle.hwnd.get(), area)
    {
        tracing::warn!(%error, "a window is not where it should be");
    }
}
