//! Puts the student's windows on the real monitors.

use jiff::{Timestamp, tz::TimeZone};
use rw_media::{Frame, jpeg, monitors};
use rw_proto::MonitorInfo;
use rw_store::{file_name, save_new};
use rw_ui::handle_of;
use rw_win::{
    folders, panels,
    place::{Area, Side, corner, in_front, leave_out_of_pictures, on_top, opening},
};
use slint::{
    ComponentHandle, PhysicalPosition, PhysicalSize, Rgba8Pixel, SharedPixelBuffer, Window,
    winit_030::WinitWindowAccessor,
};

use crate::{
    Surroundings,
    ui::{
        BannerWindow, CallWindow, CameraWindow, EyesUpWindow, LetterWindow, MoreTimeWindow,
        NotesWindow, ShareWindow,
    },
};

/// Where a call begins, below the banner, in logical pixels.
const BELOW_BANNER: f32 = 48.0;
/// How large a shared screen opens beside the student's work, in logical pixels.
const SHARED_SIZE: (f32, f32) = (960.0, 640.0);
const PICTURE_QUALITY: u8 = 92;

pub struct RealScreen {
    /// During practice nothing covers a monitor, so that the PC can still be used.
    pub careful: bool,
}

impl Surroundings for RealScreen {
    fn monitors(&self) -> usize {
        if self.careful { 1 } else { monitors().map_or(1, |monitors| monitors.len()) }
    }

    fn banner(&self, window: &BannerWindow) {
        place_at_top(window.window(), 0.0);
    }

    fn call(&self, window: &CallWindow) {
        place_at_top(window.window(), BELOW_BANNER);
    }

    fn notes(&self, window: &NotesWindow) {
        place_in_corner(window.window(), Side::Right);
    }

    fn camera(&self, window: &CameraWindow, below: f32) {
        let is_on = window.get_on();
        // Whoever watches, records or shares this screen shouldn't get the student's
        // face with it.
        if let Some(handle) = handle_of(window.window())
            && let Err(error) = leave_out_of_pictures(handle, is_on)
        {
            tracing::warn!(%error, "the student's own picture can be seen on their screen");
        }
        if is_on {
            place_in_corner(window.window(), Side::Left);
        } else {
            place_at_top(window.window(), BELOW_BANNER + below);
        }
    }

    fn cover(&self, window: &EyesUpWindow, monitor: usize) {
        let Ok(monitors) = monitors() else { return };
        let Some(area) = monitors.get(monitor).map(whole) else { return };
        let small = Area { left: area.left + 60, top: area.top + 120, width: 640, height: 360 };
        place(window.window(), if self.careful { small } else { area });
    }

    fn close_panels(&self) {
        if !self.careful
            && let Err(error) = panels::close()
        {
            tracing::warn!(%error, "a panel of Windows may lie above a covered screen");
        }
    }

    fn place_shared(&self, window: &ShareWindow) {
        let area = match window.get_covering() && !self.careful {
            true => main_monitor().as_ref().map(whole),
            false => match opening(SHARED_SIZE, None) {
                Ok(opening) => Some(opening.area),
                Err(error) => {
                    tracing::warn!(%error, "no place was found for a shared screen");
                    None
                }
            },
        };
        let Some(area) = area else { return };
        let (corner, size) = (
            PhysicalPosition::new(area.left, area.top),
            PhysicalSize::new(area.width as u32, area.height as u32),
        );
        // Windows draws all of it anew even if nothing changes.
        let window = window.window();
        if window.position() != corner || window.size() != size {
            window.set_position(corner);
            window.set_size(size);
        }
    }

    fn raise_shared(&self, window: &ShareWindow) -> bool {
        let stays = !window.get_can_close();
        handle_of(window.window()).is_some_and(|handle| {
            raise(handle, stays);
            true
        })
    }

    fn raise_letter(&self, window: &LetterWindow) {
        if let Some(handle) = handle_of(window.window()) {
            raise(handle, true);
        }
    }

    fn hand_over(&self, window: &MoreTimeWindow) -> bool {
        // The person who clicked is using one of our windows, so Windows allows it.
        let handed_over = window.window().with_winit_window(|window| window.focus_window());
        handed_over.is_some()
    }

    fn save_picture(
        &self,
        name: &str,
        picture: &SharedPixelBuffer<Rgba8Pixel>,
    ) -> Result<String, String> {
        let folder = folders::pictures().map_err(|error| error.to_string())?.join("Roomwright");
        let now = Timestamp::now().to_zoned_datetime(TimeZone::system());
        let time = now.strftime("%Y-%m-%d %H.%M.%S").to_string();
        let path = folder.join(format!("{} {time}.jpg", file_name(name)));
        let frame = Frame::from_rgba(picture.width(), picture.height(), picture.as_bytes());
        let jpeg = frame.and_then(|frame| jpeg::encode(&frame, PICTURE_QUALITY));
        save_new(&path, &jpeg.map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
        Ok(folder.display().to_string())
    }
}

/// The main one comes first.
fn main_monitor() -> Option<MonitorInfo> {
    monitors().ok()?.into_iter().next()
}

fn whole(monitor: &MonitorInfo) -> Area {
    Area {
        left: monitor.left,
        top: monitor.top,
        width: monitor.width as i32,
        height: monitor.height as i32,
    }
}

fn place_in_corner(window: &Window, side: Side) {
    let size = window.size();
    match corner((size.width as i32, size.height as i32), side) {
        Ok(area) => place(window, area),
        Err(error) => tracing::warn!(%error, "no place was found in the corner"),
    }
}

/// In the middle of the main monitor, so many logical pixels below its upper edge.
fn place_at_top(window: &Window, below: f32) {
    let Some(main) = main_monitor() else { return };
    let size = window.size();
    let area = Area {
        left: main.left + (main.width as i32 - size.width as i32) / 2,
        top: main.top + (below * window.scale_factor()) as i32,
        width: size.width as i32,
        height: size.height as i32,
    };
    place(window, area);
}

/// A window that has only just been opened is placed the next time.
fn place(window: &Window, area: Area) {
    if let Some(handle) = handle_of(window)
        && let Err(error) = on_top(handle, area)
    {
        tracing::warn!(%error, "a window is not where it should be");
    }
}

fn raise(handle: isize, stay: bool) {
    if let Err(error) = in_front(handle, stay) {
        tracing::warn!(%error, "a window may be hidden behind others");
    }
}
