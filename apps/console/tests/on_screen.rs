//! What only shows on a real monitor. Small windows open for a moment, and nothing
//! is captured.

use std::{cell::RefCell, rc::Rc, time::Duration};

use roomwright_console::{
    own_screen::{self, OwnScreen, RealScreen},
    ui::ShareStrip,
};
use rw_proto::MonitorChoice;
use rw_ui::handle_of;
use rw_win::place::{is_left_out_of_pictures, is_own_in_front};
use slint::{
    ComponentHandle, Timer,
    winit_030::winit::{event_loop::EventLoop, platform::windows::EventLoopBuilderExtWindows},
};

const MOMENT: Duration = Duration::from_millis(400);

fn is_left_out(strip: &ShareStrip) -> bool {
    is_left_out_of_pictures(handle_of(strip.window()).expect("it is open")).unwrap()
}

fn open_strip() -> ShareStrip {
    let strip = ShareStrip::new().unwrap();
    strip.set_text("A test".into());
    strip.show().unwrap();
    strip
}

/// At the top edge, and as far from the left as from the right.
fn is_in_the_middle(strip: &ShareStrip, screen: &RealScreen) -> bool {
    let monitors = screen.monitors();
    let monitor = monitors.iter().find(|monitor| monitor.primary).unwrap();
    let (place, width) = (strip.window().position(), strip.window().size().width as i32);
    let left = place.x - monitor.left;
    let right = monitor.width as i32 - width - left;
    place.y == monitor.top && (left - right).abs() <= 1
}

#[test]
#[ignore = "opens windows"]
fn the_strip_lies_on_the_shared_monitor_but_in_no_picture() {
    let mut events = EventLoop::with_user_event();
    // Tests don't run on the main thread.
    events.with_any_thread(true);
    slint::BackendSelector::new()
        .with_winit_event_loop_builder(events)
        .with_winit_window_attributes_hook(own_screen::window_attributes)
        .select()
        .unwrap();
    let screen = Rc::new(RealScreen::new(true));
    let was_in_front = is_own_in_front();
    let strip = screen.strip().unwrap();
    strip.set_text("2 students see your screen".into());
    strip.show().unwrap();

    let failed = Rc::<RefCell<Vec<&str>>>::default();
    let check = {
        let failed = Rc::clone(&failed);
        move |holds: bool, what| {
            if !holds {
                failed.borrow_mut().push(what);
            }
        }
    };
    Timer::single_shot(MOMENT, move || {
        check(!is_left_out(&strip), "an ordinary window until something is shown");
        screen.keep_out(strip.window(), true);
        screen.place_strip(&strip, MonitorChoice::Primary);
        let during = open_strip();
        Timer::single_shot(MOMENT, move || {
            check(is_left_out(&strip), "the strip is in no picture");
            check(is_left_out(&during), "nor is a window that opens meanwhile");
            check(is_in_the_middle(&strip, &screen), "it lies in the middle, at the top");
            let before = strip.window().size().width;
            during.hide().unwrap();
            // With other words it has another size, and is put in the middle again.
            strip.set_text("LAB-01 can use your mouse and keyboard".into());
            strip.set_taken(true);
            Timer::single_shot(MOMENT, move || {
                check(strip.window().size().width > before, "it is as wide as its words");
                screen.place_strip(&strip, MonitorChoice::Primary);
                check(was_in_front || !is_own_in_front(), "the keyboard stays where it was");
                screen.keep_out(strip.window(), false);
                check(!is_left_out(&strip), "an ordinary window again");
                let later = open_strip();
                Timer::single_shot(MOMENT, move || {
                    check(!is_left_out(&later), "and so is the next one");
                    check(is_in_the_middle(&strip, &screen), "still in the middle");
                    slint::quit_event_loop().unwrap();
                });
            });
        });
    });
    slint::run_event_loop_until_quit().unwrap();
    assert!(failed.borrow().is_empty(), "{:?}", failed.borrow());
}
