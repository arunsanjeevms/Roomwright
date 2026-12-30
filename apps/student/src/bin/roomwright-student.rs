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
    Practice, machine,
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
    /// Takes back whatever rules have changed about Windows. Needs an administrator,
    /// and the service must have been stopped.
    Undo,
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
                let name = &console.name;
                println!("{name} can see this PC once the service has been restarted.");
                if console.may_note_pages {
                    println!(
                        "It may have this PC note the title and address of each web page. The \
                         student is told."
                    );
                }
                if console.may_ask_for_camera {
                    println!(
                        "It may ask students to switch their camera on. Only the student can \
                         do that."
                    );
                }
            })
        }
        Command::Undo => installed_folder().and_then(|folder| {
            start_log(&folder);
            match machine::undo(&folder) {
                problems if problems.is_empty() => Ok(()),
                problems => Err(anyhow::anyhow!(problems.join("\n"))),
            }
        }),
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

fn start_log(folder: &std::path::Path) {
    // Without a log file everything else still works.
    if let Ok(file) = rw_store::open_log(folder, "student") {
        let _ = tracing_subscriber::fmt().with_ansi(false).with_writer(Mutex::new(file)).try_init();
    }
}

fn as_service() -> anyhow::Result<()> {
    service::run(SERVICE_NAME, |events| {
        let work = || {
            let folder = installed_folder()?;
            start_log(&folder);
            let seat = Seat::SignedInUser(Practice::default());
            run(ServiceOptions { folder, name: None, listen: None, seat }, &events, |_| ())
        };
        work().map_err(|error| format!("{error:#}"))
    })
    .context("Windows starts this by itself. To try Roomwright out, use the command “try”")
}

fn try_out(options: TryOptions) -> anyhow::Result<()> {
    let TryOptions { folder, enrol: file, name, listen, practice, test_picture, simulate } =
        options;
    std::fs::create_dir_all(&folder)?;
    start_log(&folder);
    if let Some(file) = file {
        enrol(&folder, &file)?;
    }
    let practice = Practice { careful: practice, test_picture };
    let seat = simulate.map_or(Seat::ThisUser(practice), Seat::MadeUp);

    // Whoever started this ends it by closing its input.
    let (send, events) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = std::io::stdin().lock().read_to_end(&mut Vec::new());
        let _ = send.send(ServiceEvent::Stop);
    });
    run(ServiceOptions { folder, name, listen, seat }, &events, |service| {
        println!("Waiting for consoles at {}", service.node().address());
    })
}

/// Runs until told to stop.
fn run(
    options: ServiceOptions,
    events: &mpsc::Receiver<ServiceEvent>,
    started: impl FnOnce(&Service),
) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("starting the network threads")?;
    let service = runtime.block_on(Service::start(options))?;
    started(&service);
    while let Ok(ServiceEvent::SessionChanged) = events.recv() {
        service.session_changed();
    }
    runtime.block_on(service.stop());
    runtime.shutdown_timeout(Duration::from_secs(1));
    Ok(())
}
