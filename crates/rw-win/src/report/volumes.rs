//! Drives with a letter, as people know them.

use rw_proto::Volume;
use windows::{
    Win32::{
        Storage::FileSystem::{
            GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
        },
        System::{
            Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode, THREAD_ERROR_MODE},
            WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
        },
    },
    core::PCWSTR,
};

use crate::wide;

/// Network drives and discs are none of the PC's own.
pub(super) fn list() -> Vec<Volume> {
    let mut before = THREAD_ERROR_MODE::default();
    // SAFETY: `before` outlives the call. This keeps Windows from asking the student to
    // put something into an empty card reader.
    let is_quiet = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, Some(&mut before)) }.is_ok();
    // SAFETY: takes no arguments.
    let letters = unsafe { GetLogicalDrives() };
    let volumes = ('A'..='Z')
        .enumerate()
        .filter(|(bit, _)| letters & (1 << bit) != 0)
        .filter_map(|(_, letter)| volume(letter))
        .collect();
    if is_quiet {
        // SAFETY: gives back what was there before.
        let _ = unsafe { SetThreadErrorMode(before, None) };
    }
    volumes
}

fn volume(letter: char) -> Option<Volume> {
    let root = wide(format!(r"{letter}:\"));
    let root = PCWSTR(root.as_ptr());
    // SAFETY: the text ends in a zero.
    let kind = unsafe { GetDriveTypeW(root) };
    if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE {
        return None;
    }
    let (mut label, mut format) = ([0; 261], [0; 261]);
    let (mut size, mut free) = (0, 0);
    // SAFETY: the text ends in a zero, the buffers know their size, and both numbers
    // outlive the calls.
    let is_open = unsafe {
        GetVolumeInformationW(root, Some(&mut label), None, None, None, Some(&mut format))
            .and_then(|()| GetDiskFreeSpaceExW(root, None, Some(&mut size), Some(&mut free)))
            .is_ok()
    };
    // Without a card in it, a card reader is nothing to speak of. A locked drive is.
    (is_open || kind == DRIVE_FIXED).then(|| Volume {
        letter: format!("{letter}:"),
        label: text(&label),
        format: text(&format),
        size,
        free,
        removable: kind == DRIVE_REMOVABLE,
    })
}

fn text(buffer: &[u16]) -> String {
    let text = buffer.split(|unit| *unit == 0).next().unwrap_or_default();
    String::from_utf16_lossy(text)
}
