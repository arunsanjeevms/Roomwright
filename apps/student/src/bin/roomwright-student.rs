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

#[derive(Args)]
struct TryOptions {
    /// Keeps the settings, the key and the logs.
    #[arg(long)]
    folder: PathBuf,
    /// An enrolment file to add first.
    #[arg(long)]
    enrol: Option<PathBuf>,
    /// The name consoles see. Usually the computer's own.
    #[arg(long)]
    name: Option<String>,
    /// Where to wait for consoles, such as 127.0.0.1:47800.
    #[arg(long)]
    listen: Option<SocketAddr>,
    /// Only logs what would disturb the person at this PC.
    #[arg(long)]
    practice: bool,
    /// Shows a made-up screen instead of the real one.
    #[arg(long)]
    test_picture: bool,
    /// Makes up the student too, and opens no windows. Give each a number.
    #[arg(long, value_name = "NUMBER", conflicts_with_all = ["practice", "test_picture"])]
    simulate: Option<u32>,
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Service => as_service(),
        Command::Enrol { file } => {
            installed_folder().and_then(|folder| enrol(&folder, &file)).map(|console| {
                println!("{console} can see this PC once the service has been restarted.");
            })
        }
        Command::Try(options) => try_out(options),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error:#}");
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}
