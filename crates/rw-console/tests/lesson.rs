//! A real console and real student PCs, talking over real connections on this
//! computer. Only the screens are made up.

mod common;

use std::{net::SocketAddr, path::Path, time::Duration};

use common::{PATIENCE, Student, Teacher, eventually};
use rw_console::{AddError, ConsoleEvent, LinkState, RequestError};
use rw_link::{Identity, LinkOptions, Token};
use rw_media::{Applied, Canvas};
use rw_proto::{
    Capabilities, Codec, Command, Hello, LookCommand, MonitorChoice, Reply, Role, StreamId,
    ToConsole, ToStudent, ViewOptions, WallOptions, decode, encode, frame::Channel,
};
use rw_store::{ActionLog, Outcome, SettingsFile};
use rw_student::{EnrolledConsole, StudentSettings};
use tempfile::TempDir;
use tokio::{net::TcpStream, time::timeout};

const WALL: WallOptions = WallOptions {
    stream: StreamId(1),
    monitor: MonitorChoice::Primary,
    interval_ms: 100,
    max_width: 320,
    max_height: 200,
    quality: 70,
};

fn log(folder: &Path) -> Vec<(String, String, String, Outcome)> {
    let log = ActionLog::open(folder.join("actions.redb")).unwrap();
    let all = log.between(jiff::Timestamp::MIN, jiff::Timestamp::MAX, 100).unwrap();
    all.into_iter()
        .map(|logged| logged.record)
        .map(|r| (r.actor, r.target, r.action, r.outcome))
        .collect()
}
