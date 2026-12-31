//! The service on a student PC, and a way to try it without installing it.

use std::{
    io::Read,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{Mutex, mpsc},
    time::Duration,
};

use anyhow::{Context, bail, ensure};
use clap::{Args, Parser, Subcommand};
use jiff::Timestamp;
use roomwright_student::{
    Practice,
    service::{
        SERVICE_NAME, Seat, Service, ServiceOptions, enrol, installed_folder, read_enrolment,
    },
    setup::{self, ThisPc},
};
use rw_link::EnrolmentFile;
use rw_win::{
    accounts,
    service::{self, ServiceEvent},
};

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
    /// Makes this program a service, starts it, and lets a console see this PC. The
    /// installer does this. Needs an administrator.
    Install(InstallOptions),
    /// Succeeds if the service runs and knows the console. Needs an administrator.
    Check(InstallOptions),
    /// Stops the service, takes back what rules have changed, and deletes everything
    /// but the programs. Needs an administrator.
    Remove {
        /// Even if something that rules have changed can't be taken back.
        #[arg(long)]
        anyway: bool,
    },
    /// Runs without being installed, until its input is closed.
    Try(TryOptions),
}

#[derive(Args)]
struct InstallOptions {
    /// The enrolment file that the console made. It can be left out if a console may
    /// see this PC already.
    #[arg(long)]
    enrol: Option<PathBuf>,
    /// Passes over a file that was used here before, also after it has expired. This
    /// is for scripts that run more than once.
    #[arg(long)]
    once: bool,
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
    /// Gives the made-up student a full HD screen.
    #[arg(long, requires = "simulate")]
    full_hd: bool,
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Service => as_service(),
        Command::Install(options) => install(options),
        Command::Check(options) => check(options),
        Command::Remove { anyway } => remove(anyway),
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

/// Where the service keeps its things, for whoever may change them.
fn folder_for_administrators() -> anyhow::Result<PathBuf> {
    ensure!(accounts::is_elevated(), "this needs an administrator");
    installed_folder()
}

/// Warnings go where errors go, but the program still succeeds.
fn warn(warnings: Vec<String>) {
    for warning in warnings {
        tracing::warn!("{warning}");
        eprintln!("{warning}.");
    }
}

fn install(options: InstallOptions) -> anyhow::Result<()> {
    let folder = folder_for_administrators()?;
    start_log(&folder);
    let mut file = None;
    if let Some(path) = &options.enrol {
        let text = read_enrolment(path)?;
        let is_new = !options.once
            || !setup::has_used(&folder, &EnrolmentFile::from_text(&text, Timestamp::MIN)?)?;
        if is_new {
            file = Some(EnrolmentFile::from_text(&text, Timestamp::now())?);
        }
    }
    if let Some(file) = &file {
        println!("{} can see this PC from now on.", file.console_name);
    }
    warn(setup::install(&folder, &std::env::current_exe()?, file, &ThisPc)?);
    Ok(())
}

fn check(options: InstallOptions) -> anyhow::Result<()> {
    let folder = folder_for_administrators()?;
    let file = match &options.enrol {
        Some(path) => Some(EnrolmentFile::from_text(&read_enrolment(path)?, Timestamp::MIN)?),
        None => None,
    };
    if !setup::is_done(&folder, file.as_ref(), &ThisPc)? {
        bail!("something has to be done yet");
    }
    Ok(())
}

fn remove(anyway: bool) -> anyhow::Result<()> {
    // Without a log, because that is deleted as well.
    warn(setup::remove(&folder_for_administrators()?, anyway, &ThisPc)?);
    Ok(())
}

fn start_log(folder: &Path) {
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
    let TryOptions { folder, enrol: file, name, listen, practice, test_picture, simulate, full_hd } =
        options;
    std::fs::create_dir_all(&folder)?;
    start_log(&folder);
    if let Some(file) = file {
        enrol(&folder, &file)?;
    }
    let practice = Practice { careful: practice, test_picture };
    let seat = simulate.map_or(Seat::ThisUser(practice), |seed| Seat::MadeUp { seed, full_hd });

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
