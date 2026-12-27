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
