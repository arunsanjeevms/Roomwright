//! The service on a student PC, and a way to try it without installing it.

use std::{
    io::Read,
    net::SocketAddr,
    path::PathBuf,
    process::ExitCode,
    sync::{Mutex, mpsc},
    time::Duration,
};

use anyhow::Context;
use clap::{Args, Parser, Subcommand};
use roomwright_student::{
    Practice,
    service::{SERVICE_NAME, Seat, Service, ServiceOptions, enrol, installed_folder},
};
use rw_win::service::{self, ServiceEvent};

/// Roomwright on a student PC.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Started by Windows, not by hand.
    Service,
    /// Lets a console see this PC. Needs an administrator.
    Enrol {
        /// The enrolment file that the console made.
        file: PathBuf,
    },
    /// Runs without being installed, until its input is closed.
    Try(TryOptions),
}
