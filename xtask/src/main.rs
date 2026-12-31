//! Chores for working on Roomwright. Run them with `cargo xtask <command>`.

mod dist;
mod e2e;
mod real;
mod shots;

use std::{path::Path, process::Command as Process};

use anyhow::{Context, ensure};
use clap::{Parser, Subcommand};

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Runs a console against real student processes on this PC.
    E2e(e2e::Options),
    /// Installs a student PC's half on this PC, tries it and removes it. Only for PCs
    /// that are there for tests.
    Real(real::Options),
    /// Draws every window at 100 to 200% and compares it with its approved picture.
    Shots(shots::Options),
    /// Builds the installer, `dist/RoomwrightSetup.exe`.
    Dist,
}

/// The project's folder.
fn root() -> anyhow::Result<&'static Path> {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().context("xtask has a parent")
}

/// Builds some of the programs. All packages take part in choosing the features of
/// what they share, so that no chore makes the next one build it all again.
fn build(bins: &[&str], release: bool, payload: Option<&Path>) -> anyhow::Result<()> {
    let mut cargo = Process::new(env!("CARGO"));
    cargo.current_dir(root()?).args(["build", "--locked", "--workspace", "--exclude", "xtask"]);
    cargo.args(bins.iter().flat_map(|bin| ["--bin", bin]));
    if release {
        cargo.arg("--release");
    }
    if let Some(payload) = payload {
        cargo.env("RW_PAYLOAD", payload);
    }
    ensure!(cargo.status()?.success(), "{} could not be built", bins.join(" and "));
    Ok(())
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::E2e(options) => e2e::run(options),
        Command::Real(options) => real::run(options),
        Command::Shots(options) => shots::run(options),
        Command::Dist => dist::run(),
    }
}
