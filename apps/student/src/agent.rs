//! What runs in the session of whoever is signed in: the desk, the tray icon and
//! the student's windows. The service starts it and holds the other end of its
//! pipes.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    sync::{Arc, mpsc},
    time::Duration,
};

use anyhow::Context;
use rw_student::run_agent;
use rw_win::{closing, session, system};
use slint::{ComponentHandle, Timer, TimerMode, winit_030::winit::window::WindowAttributes};
use tokio::fs::File;

use crate::{Practice, RealPc, SceneInbox, StudentWindows, screen::RealScreen, ui::Tray};

/// A window that has just been opened can be placed after this.
const SOON: Duration = Duration::from_millis(40);
const NOW_AND_THEN: Duration = Duration::from_millis(500);

thread_local! {
    static CURRENT: RefCell<Weak<StudentWindows>> = const { RefCell::new(Weak::new()) };
}

fn with_windows(action: fn(&StudentWindows)) {
    if let Some(windows) = CURRENT.with_borrow(Weak::upgrade) {
        action(&windows);
    }
}

/// Runs until the service hangs up.
pub fn run(practice: Practice) -> anyhow::Result<()> {
    let (from_service, to_service) = session::inherited_pipes()
        .context("this program is started by the Roomwright service, not by hand")?;
    slint::BackendSelector::new()
        // A message must not take the keyboard away in the middle of a word.
        .with_winit_window_attributes_hook(|window: WindowAttributes| window.with_active(false))
        .select()?;
    // Without it, the banner could be frozen by closing every window.
    if !closing::protect_event_loop() {
        tracing::warn!("the event loop could not be protected");
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("starting the background threads")?;
    let inbox = SceneInbox::new(|| {
        // This fails only while the program is closing.
        let _ = slint::invoke_from_event_loop(|| with_windows(StudentWindows::update));
    });
    let pc = Arc::new(RealPc::new(practice, inbox.clone()));
    let (started, desk) = mpsc::channel();
    let link = runtime.spawn(run_agent(
        pc,
        File::from_std(from_service),
        File::from_std(to_service),
        move |desk| drop(started.send(desk)),
    ));
    let desk = desk.recv().context("the desk did not start")?;

    let name = system::computer_name().unwrap_or_else(|_| "This PC".into());
    let screen = Box::new(RealScreen { careful: practice.careful });
    let act = Rc::new(move |action| desk.student(action));
    let windows = StudentWindows::new(&name, inbox, screen, act)?;
    CURRENT.set(Rc::downgrade(&windows));
    let _tray = tray(&windows)?;
    let keeper = Timer::default();
    keeper.start(TimerMode::Repeated, NOW_AND_THEN, || {
        with_windows(StudentWindows::tick);
        with_windows(StudentWindows::keep_in_place);
    });
    // Whatever came in before there were windows.
    windows.update();

    runtime.spawn(async move {
        match link.await {
            Ok(Err(error)) => tracing::warn!(%error, "the service could not be understood"),
            Err(error) => tracing::error!(%error, "the desk failed"),
            Ok(Ok(())) => tracing::info!("the service has hung up"),
        }
        // From inside the loop, because it may not be running yet.
        let _ = slint::invoke_from_event_loop(|| drop(slint::quit_event_loop()));
    });
    slint::run_event_loop_until_quit()?;
    CURRENT.set(Weak::new());
    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// The icon shows as long as this program runs. Nothing can hide it.
fn tray(windows: &Rc<StudentWindows>) -> Result<Rc<Tray>, slint::PlatformError> {
    let tray = Rc::new(Tray::new()?);
    tray.on_open_panel(|| {
        with_windows(|windows| {
            let shown = windows.panel().show();
            if let Err(error) = shown {
                tracing::error!(%error, "the panel could not be shown");
            }
            windows.panel().window().set_minimized(false);
        });
    });
    tray.on_hand_changed(|up| {
        if let Some(windows) = CURRENT.with_borrow(Weak::upgrade) {
            windows.raise_hand(up);
        }
    });
    let icon = Rc::downgrade(&tray);
    windows.on_drawn(move |windows| {
        if let Some(tray) = icon.upgrade() {
            tray.set_summary(windows.summary().into());
            tray.set_hand_up(windows.is_hand_up());
        }
        Timer::single_shot(SOON, || with_windows(StudentWindows::keep_in_place));
    });
    tray.show()?;
    Ok(tray)
}
