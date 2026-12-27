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
