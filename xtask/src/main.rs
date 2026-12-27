//! Chores for working on Roomwright. Run them with `cargo xtask <command>`.

mod e2e;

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
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::E2e(options) => e2e::run(options),
    }
}
