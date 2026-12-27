#![windows_subsystem = "windows"]

use std::{
    cell::RefCell,
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::Mutex,
    time::Duration,
};

use anyhow::{Context, bail};
use jiff::tz::TimeZone;
use roomwright_console::{
    app::{App, Mailbox, Surroundings},
    pictures::Pictures,
};
use rw_console::{Console, ConsoleConfig};
use rw_link::Identity;
use rw_student::DEFAULT_PORT;
use rw_win::{
    dialogs::{self, FileDialog, Pick},
    folders, network,
    secrets::{Scope, SecretFile},
    system,
};
use slint::{CloseRequestResponse, ComponentHandle};
use zeroize::Zeroizing;

thread_local! {
    static CURRENT: RefCell<Weak<App>> = const { RefCell::new(Weak::new()) };
}

fn main() {
    if let Err(error) = run() {
        tracing::error!(error = format!("{error:#}"), "stopped");
        dialogs::tell("Roomwright can't start", &capital(&format!("{error:#}.")));
        std::process::exit(1);
    }
}

fn run() -> anyhow::Result<()> {
    let folder = data_folder()?;
    fs::create_dir_all(&folder).with_context(|| format!("creating {}", folder.display()))?;
    start_log(&folder);
    let identity = identity(&folder)?;

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("starting the network threads")?;
    let mailbox = Mailbox::new(|| {
        let pump = || {
            if let Some(app) = CURRENT.with_borrow(Weak::upgrade) {
                app.pump();
            }
        };
        // This fails only while the program is closing.
        let _ = slint::invoke_from_event_loop(pump);
    });
    let pictures = Pictures::start(mailbox.signals()).context("starting the picture threads")?;
    let config = ConsoleConfig { folder, listen: None };
    let started = runtime.block_on(Console::start(config, identity, pictures.handler()));
    let (console, events) = match started {
        Err(error) if error.is_in_use() => bail!("it is already open in another window"),
        started => started.context("opening your data")?,
    };
    let handle = console.handle();
    if handle.settings().display_name.is_empty() {
        let name = system::user_name().unwrap_or_else(|_| "Teacher".into());
        handle.change_settings(|settings| settings.display_name = name)?;
    }

    let app =
        App::start(handle, events, pictures, mailbox, surroundings()?, runtime.handle().clone())?;
    CURRENT.set(Rc::downgrade(&app));
    app.pump();
    let closing = Rc::downgrade(&app);
    app.window().window().on_close_requested(move || {
        if let Some(app) = closing.upgrade() {
            app.remember_view();
        }
        // The close-up window may still be open, but goes with the console.
        let _ = slint::quit_event_loop();
        CloseRequestResponse::HideWindow
    });
    app.window().show()?;
    slint::run_event_loop_until_quit()?;

    CURRENT.set(Weak::new());
    drop(app);
    runtime.block_on(console.stop());
    runtime.shutdown_timeout(Duration::from_secs(1));
    Ok(())
}
