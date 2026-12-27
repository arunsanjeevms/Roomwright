//! The student side split in two, as on a real PC: the network here, and the desk
//! behind a pair of pipes.

mod common;

use std::{net::SocketAddr, sync::Arc};

use common::{Teacher, eventually};
use rw_console::{ConsoleEvent, LinkState, RequestError};
use rw_link::Identity;
use rw_proto::{
    Capabilities, Command, HelpCommand, Hold, LookCommand, MediaPayload, MonitorChoice, PublicKey,
    Refusal, Reply, Role, ScreenState, StreamId, WallOptions,
};
use rw_store::SettingsFile;
use rw_student::{
    Node, NodeConfig, SimulatedPc, StudentAction, StudentSettings, Switchboard, run_agent,
};
use tempfile::TempDir;
use tokio::{sync::oneshot, task::JoinHandle};

const WALL: WallOptions = WallOptions {
    stream: StreamId(1),
    monitor: MonitorChoice::Primary,
    interval_ms: 50,
    max_width: 320,
    max_height: 200,
    quality: 70,
};

struct Service {
    node: Node,
    board: Switchboard,
    _folder: TempDir,
}

/// Somebody signs in: an agent starts and is connected with pipes.
async fn sign_in(board: &Switchboard, seed: u32) -> (Desk, JoinHandle<()>) {
    let (near, far) = tokio::io::duplex(64 * 1024);
    let (from_agent, to_agent) = tokio::io::split(near);
    let (from_service, to_service) = tokio::io::split(far);
    let pc = Arc::new(SimulatedPc::new(seed));
    let (send_desk, desk) = oneshot::channel();
    let agent = tokio::spawn(run_agent(pc.clone(), from_service, to_service, |desk| {
        let _ = send_desk.send(desk);
    }));
    let board = board.clone();
    let served = tokio::spawn(async move { board.serve(from_agent, to_agent).await });
    (Desk { pc, desk: desk.await.unwrap(), agent }, served)
}
