//! A server on which several students work at the same time.

mod common;

use std::{net::SocketAddr, sync::Arc};

use common::{Student, Teacher, eventually};
use rw_console::{ConsoleEvent, LinkState, RequestError};
use rw_link::Identity;
use rw_proto::{
    Capabilities, Command, LookCommand, MonitorChoice, PublicKey, Role, StreamId, WallOptions,
    Workplace,
};
use rw_store::SettingsFile;
use rw_student::{Desk, EnrolledConsole, Kind, Node, NodeConfig, SimulatedPc, StudentSettings};
use tempfile::TempDir;
use tokio::sync::watch;

const HERE: [u8; 4] = [127, 0, 0, 1];

/// A node of its own, as the service of a server starts them.
async fn node(
    folder: &TempDir,
    name: &str,
    seed: u32,
    console: EnrolledConsole,
    kind: Kind,
) -> Node {
    let settings = StudentSettings { consoles: vec![console], ..StudentSettings::default() };
    SettingsFile::new(folder.path().join("student.toml")).save(&settings).unwrap();
    let pc = Arc::new(SimulatedPc::new(seed));
    let config = NodeConfig {
        name: name.into(),
        folder: folder.path().into(),
        listen: Some(SocketAddr::from((HERE, 0))),
        media: Capabilities::default(),
        dry_run: true,
        kind,
    };
    let desk = Desk::start(pc.clone());
    Node::start(config, Identity::generate().unwrap(), desk, pc).await.unwrap()
}

fn told(node: &Node, name: &str) -> Workplace {
    Workplace { key: node.public_key(), name: name.into(), port: node.address().port() }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn everybody_on_a_server_has_a_desk() {
    let mut teacher = Teacher::start(None).await;
    let enrolled: EnrolledConsole = teacher.enrolment(Role::Teacher).into();
    let vouched_for = EnrolledConsole { token: None, ..enrolled.clone() };
    let folders = [(); 3].map(|()| TempDir::new().unwrap());
    let amira = node(&folders[0], "amira (TS-01)", 1, vouched_for.clone(), Kind::Workplace).await;
    let hugo = node(&folders[1], "hugo (TS-01)", 2, vouched_for, Kind::Workplace).await;
    let (tell, there) = watch::channel(vec![told(&amira, "amira (TS-01)")]);
    let server = node(&folders[2], "TS-01", 3, enrolled, Kind::Server(there)).await;
    let handle = teacher.handle.clone();
    let names = |handle: &rw_console::ConsoleHandle| {
        let mut names: Vec<_> = handle.settings().pcs.into_iter().map(|pc| pc.name).collect();
        names.sort();
        names
    };

    // Nobody has to do anything but add the server.
    handle.add_by_address(server.address().to_string()).await.unwrap();
    teacher.wait_for_link(amira.public_key(), LinkState::Online).await;
    assert_eq!(names(&handle), ["TS-01", "amira (TS-01)"]);
    tell.send_modify(|there| there.push(told(&hugo, "hugo (TS-01)")));
    teacher.wait_for_link(hugo.public_key(), LinkState::Online).await;
    assert_eq!(handle.settings().pc(&hugo.public_key()).unwrap().server, Some(server.public_key()));

    // Each shows their own screen.
    let wall = WallOptions {
        stream: StreamId(1),
        monitor: MonitorChoice::Primary,
        interval_ms: 100,
        max_width: 320,
        max_height: 200,
        quality: 70,
    };
    for pc in [&amira, &hugo] {
        handle.set_wall(&pc.public_key(), Some(wall));
    }
    let mut seen: Vec<PublicKey> = Vec::new();
    while seen.len() < 2 {
        let from = teacher.next_picture(wall.stream).await.0;
        if !seen.contains(&from) {
            seen.push(from);
        }
    }
    // The hardware is the server's, and it is told once.
    eventually("the server's list", || handle.equipment(&server.public_key()).is_some()).await;
    assert!(handle.equipment(&amira.public_key()).is_none());

    // Hugo signs out. His desk stays, for the next lesson.
    tell.send_modify(|there| there.truncate(1));
    hugo.stop().await;
    let key = amira.public_key();
    let look = Command::Look(LookCommand::StopWall);
    eventually("he is gone", || {
        handle.settings().pcs.iter().filter(|pc| handle.is_online(&pc.key)).count() == 2
    })
    .await;
    assert_eq!(names(&handle), ["TS-01", "amira (TS-01)", "hugo (TS-01)"]);
    handle.request(&key, look.clone()).await.unwrap();

    // Without the server, nobody is left.
    handle.forget(&server.public_key()).unwrap();
    assert_eq!(names(&handle), <[String; 0]>::default());
    assert_eq!(handle.request(&key, look).await, Err(RequestError::Offline));
    assert_eq!(handle.settings().removed, [server.public_key()]);
}

/// A PC that isn't a server, or has been taken over, may say anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_speaks_for_somebody_elses_pc() {
    let mut teacher = Teacher::start(None).await;
    let honest = Student::start(1, vec![teacher.enrolment(Role::Teacher).into()]).await;
    let theirs = honest.node.public_key();
    teacher.handle.add_by_address(honest.address()).await.unwrap();
    teacher.wait_for_link(theirs, LinkState::Online).await;
    let before = teacher.handle.settings().pc(&theirs).cloned();

    let folder = TempDir::new().unwrap();
    let lie = Workplace { key: theirs, name: "mine now".into(), port: 1 };
    let stranger = Workplace {
        key: Identity::generate().unwrap().public(),
        name: "nobody (TS-66)".into(),
        // Somebody else answers there.
        port: honest.node.address().port(),
    };
    let there = watch::channel(vec![lie, stranger.clone()]).1;
    let console = teacher.enrolment(Role::Teacher).into();
    let liar = node(&folder, "TS-66", 2, console, Kind::Server(there)).await;
    teacher.handle.add_by_address(liar.address().to_string()).await.unwrap();
    let is_new = |event: &ConsoleEvent| matches!(event, ConsoleEvent::PcChanged(key) if *key == stranger.key);
    teacher.wait_for("the stranger's desk", is_new).await;
    assert_eq!(teacher.handle.settings().pc(&theirs).cloned(), before);
    assert!(teacher.handle.is_online(&theirs));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!teacher.handle.is_online(&stranger.key), "the key has to be right");
}
