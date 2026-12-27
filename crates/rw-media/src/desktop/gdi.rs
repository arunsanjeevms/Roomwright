//! Captures a monitor by copying the screen with GDI. It is slower than
//! duplication and has to find out for itself whether anything changed.

use std::time::{Duration, Instant};

use rw_proto::MonitorInfo;
use windows::{
    Win32::{
        Foundation::E_FAIL,
        Graphics::{
            Dxgi::DXGI_ERROR_WAIT_TIMEOUT,
            Gdi::{BitBlt, GetDC, HDC, ReleaseDC, SRCCOPY},
        },
    },
    core::Result,
};

use super::{
    CapturePath,
    bitmap::Bitmap,
    cursor::Cursor,
    engine::Capture,
    image::{Image, Turn},
};
use crate::{BYTES_PER_PIXEL, Frame};

/// Copying the screen more often than this would keep a CPU core busy.
const INTERVAL: Duration = Duration::from_millis(50);
/// After this long, it is worth finding out whether duplication works again.
const LIFETIME: Duration = Duration::from_secs(30);

pub struct GdiCapture {
    monitor: MonitorInfo,
    bitmap: Bitmap,
    picture: Vec<u8>,
    opened: Instant,
    looked: Option<Instant>,
}

impl GdiCapture {
    pub fn open(monitor: &MonitorInfo) -> Result<Self> {
        Ok(Self {
            monitor: monitor.clone(),
            bitmap: Bitmap::new(monitor.width, monitor.height)?,
            picture: Vec::new(),
            opened: Instant::now(),
            looked: None,
        })
    }

    fn copy_screen(&mut self) -> Result<()> {
        let MonitorInfo { left, top, width, height, .. } = self.monitor;
        let screen = ScreenDc::get()?;
        let canvas = self.bitmap.canvas()?;
        // SAFETY: both contexts are valid until the end of this function.
        unsafe {
            let (width, height) = (width as i32, height as i32);
            BitBlt(canvas.context, 0, 0, width, height, Some(screen.0), left, top, SRCCOPY)?;
        }
        // The pointer belongs to some other program and can vanish at any moment.
        // That is no reason to go without a picture.
        if let Ok(Some(cursor)) = Cursor::now() {
            _ = cursor.draw(&canvas, (left, top));
        }
        Ok(())
    }
}

impl Capture for GdiCapture {
    fn refresh(&mut self, wait: Duration) -> Result<bool> {
        if self.opened.elapsed() > LIFETIME {
            return Err(DXGI_ERROR_WAIT_TIMEOUT.into());
        }
        if let Some(looked) = self.looked {
            let pause = INTERVAL.saturating_sub(looked.elapsed());
            std::thread::sleep(pause.min(wait));
            if pause > wait {
                return Ok(false);
            }
        }
        self.looked = Some(Instant::now());
        self.copy_screen()?;
        let copied = self.bitmap.pixels();
        let changed = *copied != self.picture;
        if changed {
            self.picture.clear();
            self.picture.extend_from_slice(copied);
        }
        Ok(changed)
    }

    fn draw_picture(&self, target: &mut Frame, at: (u32, u32)) -> Result<()> {
        let MonitorInfo { width, height, .. } = self.monitor;
        let pitch = width as usize * BYTES_PER_PIXEL;
        Image { pixels: &self.picture, pitch, width, height, turn: Turn::None }.draw(target, at);
        Ok(())
    }

    fn draw_pointer(&self, _: &mut Frame, _: (u32, u32)) {
        // It is already in the picture.
    }

    fn path(&self) -> CapturePath {
        CapturePath::Gdi
    }
}

/// The whole screen, as something to copy from. The thread that got it has to
/// give it back.
struct ScreenDc(HDC);

impl ScreenDc {
    fn get() -> Result<Self> {
        // SAFETY: the call has no preconditions.
        let context = unsafe { GetDC(None) };
        if context.is_invalid() { Err(E_FAIL.into()) } else { Ok(Self(context)) }
    }
}

impl Drop for ScreenDc {
    fn drop(&mut self) {
        // SAFETY: the context came from `GetDC` and isn't used again.
        unsafe { ReleaseDC(None, self.0) };
    }
}
