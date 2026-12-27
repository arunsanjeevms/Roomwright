//! A teacher and students for the end-to-end tests.
#![allow(dead_code, reason = "each test program uses a part of this")]

use std::{net::SocketAddr, sync::Arc, time::Duration};

use rw_console::{Console, ConsoleConfig, ConsoleEvent, ConsoleHandle, ConsoleSettings, LinkState};
use rw_link::{EnrolmentFile, Identity};
use rw_proto::{Capabilities, MediaPacket, PublicKey, Role, StreamId};
use rw_store::SettingsFile;
use rw_student::{
    Desk, DeskHandle, EnrolledConsole, Node, NodeConfig, SimulatedPc, StudentSettings, Watching,
};
use tempfile::TempDir;
use tokio::{sync::mpsc, time::timeout};

pub const PATIENCE: Duration = Duration::from_secs(10);

pub async fn eventually(what: &str, check: impl Fn() -> bool) {
    let end = tokio::time::Instant::now() + PATIENCE;
    while !check() {
        assert!(tokio::time::Instant::now() < end, "gave up waiting until {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub struct Teacher {
    pub console: Console,
    pub handle: ConsoleHandle,
    pub events: mpsc::UnboundedReceiver<ConsoleEvent>,
    pub pictures: mpsc::UnboundedReceiver<(PublicKey, MediaPacket)>,
    pub folder: TempDir,
}
