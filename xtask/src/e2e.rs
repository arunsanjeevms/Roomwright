//! A whole classroom on this PC: one console core and many student programs, each
//! a process of its own with a made-up student. Everything stays on loopback.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    io::{BufRead, BufReader},
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Child, Command as Process, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, bail, ensure};
use roomwright_console::pictures::{Pictures, Signals, WALL};
use rw_console::{Console, ConsoleConfig, ConsoleEvent, ConsoleHandle, ConsoleSettings, LinkState};
use rw_link::Identity;
use rw_proto::{
    Command, Hold, Letter, LetterKind, MessageId, MonitorChoice, PublicKey, Role, TalkCommand,
    WallOptions,
};
use rw_store::SettingsFile;
use rw_win::usage::{self, Usage};
use tempfile::TempDir;
use tokio::{sync::mpsc, time::timeout};

const PATIENCE: Duration = Duration::from_secs(60);

#[derive(clap::Args)]
pub struct Options {
    /// How many student PCs.
    #[arg(long, default_value_t = 30)]
    students: u32,
    /// How long to measure, in seconds.
    #[arg(long, default_value_t = 15)]
    seconds: u64,
    /// Use the optimised programs.
    #[arg(long)]
    release: bool,
    /// Also write the results here.
    #[arg(long)]
    report: Option<PathBuf>,
}

pub fn run(options: Options) -> anyhow::Result<()> {
    build(options.release)?;
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let report = runtime.block_on(classroom(&options))?;
    if let Some(path) = &options.report {
        std::fs::write(path, report)?;
    }
    Ok(())
}

fn build(release: bool) -> anyhow::Result<()> {
    let mut cargo = Process::new("cargo");
    cargo.args(["build", "--offline", "--quiet", "-p", "roomwright-student", "--bins"]);
    if release {
        cargo.arg("--release");
    }
    ensure!(cargo.status()?.success(), "the student programs could not be built");
    Ok(())
}

/// One student PC. It ends when this is dropped.
struct Student {
    number: u32,
    process: Child,
    address: SocketAddr,
}

impl Drop for Student {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Student {
    fn start(
        program: &Path,
        folder: &Path,
        number: u32,
        enrolment: Option<&Path>,
        listen: SocketAddr,
    ) -> anyhow::Result<Self> {
        let mut command = Process::new(program);
        command
            .arg("try")
            .arg("--folder")
            .arg(folder.join(format!("student-{number}")))
            .args(["--simulate", &number.to_string()])
            .args(["--name", &format!("LAB-{number:02}")])
            .args(["--listen", &listen.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if let Some(file) = enrolment {
            command.arg("--enrol").arg(file);
        }
        let mut process = command.spawn().context("starting a student")?;
        let mut line = String::new();
        let output = process.stdout.take().context("no output")?;
        BufReader::new(output).read_line(&mut line)?;
        let address = line.trim().rsplit(' ').next().and_then(|address| address.parse().ok());
        let Some(address) = address else { bail!("student {number} did not start: {line}") };
        Ok(Self { number, process, address })
    }

    /// Ends it the way Windows shuts a service down.
    fn close(mut self) -> anyhow::Result<bool> {
        drop(self.process.stdin.take());
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if let Some(status) = self.process.try_wait()? {
                return Ok(status.success());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(false)
    }
}
