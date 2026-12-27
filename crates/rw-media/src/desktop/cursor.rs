//! The mouse pointer as GDI knows it, which is always up to date.

use rw_proto::MonitorInfo;
use windows::{
    Win32::{
        Foundation::{E_FAIL, POINT},
        Graphics::Gdi::{BITMAP, GetObjectW, HBITMAP},
        UI::WindowsAndMessaging::{
            CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetIconInfo, HCURSOR,
            ICONINFO,
        },
    },
    core::{Owned, Result},
};

use super::{
    bitmap::{Bitmap, Canvas},
    image::{Image, Turn},
};
use crate::{BYTES_PER_PIXEL, Frame, frame::Area};

pub struct Cursor {
    handle: HCURSOR,
    /// The point that clicks, on the desktop.
    tip: (i32, i32),
    /// The top left corner of what is drawn.
    corner: (i32, i32),
    width: u32,
    height: u32,
}

impl Cursor {
    /// The pointer as it is now, or `None` while it is hidden.
    pub fn now() -> Result<Option<Self>> {
        let size = size_of::<CURSORINFO>() as u32;
        let mut info = CURSORINFO { cbSize: size, ..Default::default() };
        // SAFETY: `cbSize` tells Windows how long the structure is.
        unsafe { GetCursorInfo(&mut info)? };
        let POINT { x, y } = info.ptScreenPos;
        (info.flags == CURSOR_SHOWING).then(|| Self::at(info.hCursor, (x, y))).transpose()
    }

    fn at(handle: HCURSOR, tip: (i32, i32)) -> Result<Self> {
        let mut icon = ICONINFO::default();
        // SAFETY: `icon` is writable. Both bitmaps in it are copies that the caller
        // has to delete, which `Owned` does.
        let (mask, colour) = unsafe {
            GetIconInfo(handle.into(), &mut icon)?;
            (Owned::new(icon.hbmMask), Owned::new(icon.hbmColor))
        };
        let (width, height) = if colour.is_invalid() {
            // Such a pointer consists of two masks, one above the other.
            let (width, height) = size_of_bitmap(*mask)?;
            (width, height / 2)
        } else {
            size_of_bitmap(*colour)?
        };
        let corner = (tip.0 - icon.xHotspot as i32, tip.1 - icon.yHotspot as i32);
        Ok(Self { handle, tip, corner, width, height })
    }

    pub fn is_on(&self, monitor: &MonitorInfo) -> bool {
        let is_within =
            |at: i32, start: i32, length: u32| at >= start && at.abs_diff(start) < length;
        is_within(self.tip.0, monitor.left, monitor.width)
            && is_within(self.tip.1, monitor.top, monitor.height)
    }

    /// Draws the pointer. The canvas shows the desktop from `corner` on.
    pub fn draw(&self, canvas: &Canvas, corner: (i32, i32)) -> Result<()> {
        let (x, y) = (self.corner.0 - corner.0, self.corner.1 - corner.1);
        // SAFETY: the context is valid. If the pointer's owner has deleted it, the
        // call fails.
        unsafe { DrawIconEx(canvas.context, x, y, self.handle.into(), 0, 0, 0, None, DI_NORMAL) }
    }

    /// Draws the pointer into a frame that shows the desktop from `corner` on. GDI
    /// has to see what is under it, because some pointers invert that.
    pub fn draw_into(&self, frame: &mut Frame, corner: (i32, i32)) -> Result<()> {
        let Some((x, width)) = overlap(self.corner.0, corner.0, self.width, frame.width) else {
            return Ok(());
        };
        let Some((y, height)) = overlap(self.corner.1, corner.1, self.height, frame.height) else {
            return Ok(());
        };
        let mut under = Vec::new();
        frame.copy_out(Area { x, y, width, height }, &mut under);
        let mut bitmap = Bitmap::new(width, height)?;
        bitmap.pixels().copy_from_slice(&under);
        self.draw(&bitmap.canvas()?, (corner.0 + x as i32, corner.1 + y as i32))?;
        let pitch = width as usize * BYTES_PER_PIXEL;
        let turn = Turn::None;
        Image { pixels: bitmap.pixels(), pitch, width, height, turn }.draw(frame, (x, y));
        Ok(())
    }
}

/// The part of a side that lies within the frame, as start and length.
fn overlap(start: i32, frame_start: i32, length: u32, limit: u32) -> Option<(u32, u32)> {
    let start = i64::from(start) - i64::from(frame_start);
    let end = (start + i64::from(length)).min(i64::from(limit));
    let start = start.max(0);
    (start < end).then(|| (start as u32, (end - start) as u32))
}

fn size_of_bitmap(bitmap: HBITMAP) -> Result<(u32, u32)> {
    let mut found = BITMAP::default();
    let size = size_of::<BITMAP>() as i32;
    // SAFETY: `found` has room for `size` bytes.
    let written = unsafe { GetObjectW(bitmap.into(), size, Some((&raw mut found).cast())) };
    if written != size {
        return Err(E_FAIL.into());
    }
    Ok((found.bmWidth.unsigned_abs(), found.bmHeight.unsigned_abs()))
}

#[cfg(test)]
mod tests {
    use windows::{
        Win32::UI::WindowsAndMessaging::{IDC_ARROW, IDC_IBEAM, LoadCursorW},
        core::PCWSTR,
    };

    use super::*;

    const GREY: [u8; 4] = [100, 150, 200, 255];

    fn cursor(name: PCWSTR, tip: (i32, i32)) -> Cursor {
        // SAFETY: the name is one of the constants for pointers built into Windows.
        Cursor::at(unsafe { LoadCursorW(None, name) }.unwrap(), tip).unwrap()
    }

    fn changed(frame: &Frame) -> Vec<(i32, i32)> {
        assert!(frame.pixels.chunks_exact(4).all(|pixel| pixel[3] == 255));
        let pixels = frame.pixels.chunks_exact(4).enumerate();
        let changed = pixels.filter(|(_, pixel)| *pixel != GREY);
        let width = frame.width as usize;
        changed.map(|(at, _)| ((at % width) as i32, (at / width) as i32)).collect()
    }

    #[test]
    fn a_resting_pointer_is_drawn_around_its_tip() {
        for name in [IDC_ARROW, IDC_IBEAM] {
            let mut frame = Frame::filled(300, 300, GREY).unwrap();
            // The frame shows the desktop from -500, 40 on.
            let cursor = cursor(name, (-350, 190));
            cursor.draw_into(&mut frame, (-500, 40)).unwrap();
            let changed = changed(&frame);
            let (width, height) = (cursor.width, cursor.height);
            assert!(
                changed.len() > 10,
                "{} pixels changed by a pointer of {width} x {height}",
                changed.len()
            );
            let (left, top) = (cursor.corner.0 + 500, cursor.corner.1 - 40);
            for (x, y) in changed {
                assert!((left..left + cursor.width as i32).contains(&x), "{x},{y}");
                assert!((top..top + cursor.height as i32).contains(&y), "{x},{y}");
            }
        }
    }

    #[test]
    fn a_pointer_at_the_edge_is_cut_off_there() {
        let whole = {
            let mut frame = Frame::filled(300, 300, GREY).unwrap();
            cursor(IDC_ARROW, (100, 100)).draw_into(&mut frame, (0, 0)).unwrap();
            changed(&frame)
        };
        for (x, y) in [(-3, 5), (295, 5), (5, -3), (5, 295), (-3, -3), (900, 5), (i32::MIN / 2, 0)]
        {
            let mut frame = Frame::filled(300, 300, GREY).unwrap();
            cursor(IDC_ARROW, (x, y)).draw_into(&mut frame, (0, 0)).unwrap();
            let moved = whole.iter().map(|(at_x, at_y)| (at_x - 100 + x, at_y - 100 + y));
            let visible = |at: &(i32, i32)| (0..300).contains(&at.0) && (0..300).contains(&at.1);
            assert_eq!(changed(&frame), moved.filter(visible).collect::<Vec<_>>(), "at {x},{y}");
        }
    }

    #[test]
    fn a_pointer_is_on_one_monitor_only() {
        let monitor = |left: i32| MonitorInfo {
            name: String::new(),
            left,
            top: 0,
            width: 100,
            height: 100,
            primary: left == 0,
        };
        for (x, expected) in [(-1, [true, false]), (0, [false, true]), (99, [false, true])] {
            let cursor = cursor(IDC_ARROW, (x, 50));
            assert_eq!([-100, 0].map(|left| cursor.is_on(&monitor(left))), expected, "at {x}");
        }
        assert!(!cursor(IDC_ARROW, (50, 100)).is_on(&monitor(0)));
    }
}
