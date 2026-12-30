//! Captures the screen of the PC the tests run on.
//!
//! What is on it is nobody's business, so these tests look at sizes, times and
//! errors only. They must also pass on a PC that is locked or has no monitor.

use std::{
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use rw_media::{CaptureError, CapturePath, DesktopSource, Grab, ScreenSource};
use rw_proto::{MonitorChoice, MonitorInfo, ScreenState};
use windows::{
    Win32::{
        Foundation::GENERIC_ALL,
        System::{
            StationsAndDesktops::{
                CloseDesktop, CreateDesktopW, DESKTOP_CONTROL_FLAGS, DESKTOP_SWITCHDESKTOP, HDESK,
                OpenDesktopW, SwitchDesktop,
            },
            Threading::{GR_GDIOBJECTS, GetCurrentProcess, GetGuiResources},
        },
    },
    core::w,
};

const TIMEOUT: Duration = Duration::from_secs(2);

/// Windows allows a program only one duplication of a monitor at a time.
fn alone() -> MutexGuard<'static, ()> {
    static SCREEN: Mutex<()> = Mutex::new(());
    SCREEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn both_ways() -> [DesktopSource; 2] {
    [DesktopSource::new(), DesktopSource::without_duplication()]
}

fn size(monitors: &[MonitorInfo]) -> (u32, u32) {
    let side = |start: fn(&MonitorInfo) -> i32, length: fn(&MonitorInfo) -> u32| {
        let end = monitors.iter().map(|m| start(m) + length(m) as i32).max().unwrap();
        end.abs_diff(monitors.iter().map(start).min().unwrap())
    };
    (side(|m| m.left, |m| m.width), side(|m| m.top, |m| m.height))
}

#[test]
fn frames_are_as_large_as_the_monitors() {
    let _alone = alone();
    for mut source in both_ways() {
        let monitors = source.monitors().unwrap();
        assert!(monitors.iter().filter(|m| m.primary).count() <= 1);
        let mut expected = vec![(MonitorChoice::All, monitors.clone())];
        expected.extend(monitors.first().map(|m| (MonitorChoice::Primary, vec![m.clone()])));
        for (index, monitor) in monitors.iter().enumerate() {
            expected.push((MonitorChoice::Index(index as u8), vec![monitor.clone()]));
        }
        for (choice, chosen) in expected {
            match source.next_frame(choice, TIMEOUT).unwrap() {
                Grab::Frame(frame) => {
                    assert_eq!((frame.width, frame.height), size(&chosen), "{choice:?}");
                    let bytes = frame.width as usize * frame.height as usize * 4;
                    assert_eq!(frame.pixels.len(), bytes);
                    assert!(source.capture_path().is_some());
                }
                grab => println!("no frame of {choice:?} to check: {grab:?}"),
            }
        }
    }
}

#[test]
fn a_missing_monitor_is_an_error() {
    let _alone = alone();
    let mut source = DesktopSource::new();
    match source.next_frame(MonitorChoice::Index(200), Duration::ZERO) {
        Err(CaptureError::NoSuchMonitor(200)) | Ok(Grab::Blocked(_) | Grab::Unchanged) => {}
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_call_ends_on_time() {
    let _alone = alone();
    for mut source in both_ways() {
        _ = source.next_frame(MonitorChoice::Primary, TIMEOUT).unwrap();
        for timeout in [0, 30, 300].map(Duration::from_millis) {
            let start = Instant::now();
            _ = source.next_frame(MonitorChoice::Primary, timeout).unwrap();
            // Generous, because other programs may be keeping the PC busy.
            assert!(start.elapsed() < timeout + Duration::from_secs(1), "{timeout:?}");
        }
    }
}

/// If anything of a dropped source stayed behind, Windows would refuse the next
/// duplication, and the slower way would show.
#[test]
fn a_dropped_source_lets_go_of_the_screen() {
    let _alone = alone();
    let mut paths: Vec<Option<CapturePath>> = Vec::new();
    for _ in 0..4 {
        let mut source = DesktopSource::new();
        if let Grab::Frame(_) = source.next_frame(MonitorChoice::Primary, TIMEOUT).unwrap() {
            paths.push(source.capture_path());
        }
    }
    println!("captured with {paths:?}");
    assert!(paths.windows(2).all(|pair| pair[0] == pair[1]), "{paths:?}");
}

#[test]
fn gdi_objects_do_not_pile_up() {
    let _alone = alone();
    let count = || {
        // SAFETY: the handle stands for this process and needs no closing.
        unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) }
    };
    let capture = |times: usize| {
        for _ in 0..times {
            for mut source in both_ways() {
                _ = source.next_frame(MonitorChoice::Primary, TIMEOUT).unwrap();
            }
        }
    };
    capture(1);
    let before = count();
    capture(10);
    assert!(count() <= before + 2, "{before} objects became {}", count());
}

/// The client runs its source on a worker thread and may move it.
#[test]
fn a_source_can_move_between_threads() {
    let _alone = alone();
    for mut source in both_ways() {
        _ = source.next_frame(MonitorChoice::Primary, TIMEOUT).unwrap();
        let moved = std::thread::spawn(move || {
            let grab = source.next_frame(MonitorChoice::Primary, Duration::from_millis(200));
            grab.map(|_| source)
        });
        moved.join().unwrap().unwrap();
    }
}

/// Another desktop in front, until this is dropped. For sign-in and administrator prompts
/// Windows does the same.
struct Covered {
    usual: HDESK,
    other: HDESK,
}

impl Covered {
    fn new() -> Self {
        let none = DESKTOP_CONTROL_FLAGS(0);
        // SAFETY: the names end with a zero, and nothing else is a pointer.
        unsafe {
            let usual = OpenDesktopW(w!("Default"), none, false, DESKTOP_SWITCHDESKTOP.0).unwrap();
            let name = w!("Roomwright test");
            let other = CreateDesktopW(name, None, None, none, GENERIC_ALL.0, None).unwrap();
            SwitchDesktop(other).unwrap();
            Self { usual, other }
        }
    }
}

impl Drop for Covered {
    fn drop(&mut self) {
        // SAFETY: both were opened in `new`, and nothing else uses them.
        unsafe {
            let _ = SwitchDesktop(self.usual);
            let _ = CloseDesktop(self.other);
            let _ = CloseDesktop(self.usual);
        }
    }
}

/// Takes the screen away from whoever uses this PC for some seconds.
#[test]
#[ignore = "shows an empty desktop for some seconds"]
fn pictures_come_back_after_windows_has_shown_another_desktop() {
    let _alone = alone();
    for mut source in both_ways() {
        let mut see = |wanted: fn(&Grab) -> bool, state| {
            let since = Instant::now();
            loop {
                let grab = source.next_frame(MonitorChoice::Primary, TIMEOUT).unwrap();
                if wanted(&grab) && source.state() == state {
                    return since.elapsed();
                }
                assert!(since.elapsed() < Duration::from_secs(20), "still {:?}", source.state());
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        let is_picture = |grab: &Grab| matches!(grab, Grab::Frame(_));
        see(is_picture, ScreenState::Live);
        let covered = Covered::new();
        let hidden = see(|grab| matches!(grab, Grab::Blocked(_)), ScreenState::Protected);
        drop(covered);
        let back = see(is_picture, ScreenState::Live);
        println!("hidden after {hidden:.0?}, and back after {back:.0?}");
        assert!(hidden < Duration::from_secs(3) && back < Duration::from_secs(5));
    }
}
