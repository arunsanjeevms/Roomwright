//! A teacher and students for the end-to-end tests.
#![allow(dead_code, reason = "each test program uses a part of this")]

use std::{cell::Cell, net::SocketAddr, sync::Arc, time::Duration};

use rw_console::{
    Console, ConsoleConfig, ConsoleEvent, ConsoleHandle, ConsoleSettings, LinkState, Sound,
};
use rw_link::{EnrolmentFile, Identity};
use rw_proto::{Capabilities, MediaPacket, Part, PublicKey, Role, StreamId};
use rw_store::SettingsFile;
use rw_student::{
    Desk, DeskHandle, EnrolledConsole, Kind, Node, NodeConfig, SimulatedPc, StudentSettings,
    Watching,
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

impl Teacher {
    pub async fn start(listen: Option<SocketAddr>) -> Self {
        Self::start_as("Ms Okonkwo", listen).await
    }

    pub async fn start_as(name: &str, listen: Option<SocketAddr>) -> Self {
        Self::start_with(name, listen, Sound::none()).await
    }

    pub async fn start_with(name: &str, listen: Option<SocketAddr>, sound: Sound) -> Self {
        let folder = TempDir::new().unwrap();
        SettingsFile::new(folder.path().join("console.toml"))
            .save(&ConsoleSettings {
                school: "Hill Road".into(),
                display_name: name.into(),
                ..ConsoleSettings::default()
            })
            .unwrap();
        Self::open(folder, Identity::generate().unwrap(), listen, sound).await
    }

    pub async fn resume(folder: TempDir, identity: Identity, listen: Option<SocketAddr>) -> Self {
        Self::open(folder, identity, listen, Sound::none()).await
    }

    async fn open(
        folder: TempDir,
        identity: Identity,
        listen: Option<SocketAddr>,
        sound: Sound,
    ) -> Self {
        let (send, pictures) = mpsc::unbounded_channel();
        let config = ConsoleConfig { listen, sound, ..ConsoleConfig::new(folder.path().into()) };
        let media = Arc::new(move |pc, _, packet| drop(send.send((pc, packet))));
        let (console, events) = Console::start(config, identity, media).await.unwrap();
        let handle = console.handle();
        Self { console, handle, events, pictures, folder }
    }

    pub fn enrolment(&self, role: Role) -> EnrolmentFile {
        self.handle.create_enrolment(role, 1, vec![]).unwrap()
    }

    /// Waits for one particular event and ignores the others.
    pub async fn wait_for(
        &mut self,
        what: &str,
        check: impl Fn(&ConsoleEvent) -> bool,
    ) -> ConsoleEvent {
        let mut others = Vec::new();
        let search = async {
            loop {
                let event = self.events.recv().await.expect("the console stopped");
                if check(&event) {
                    return event;
                }
                others.push(event);
            }
        };
        let found = timeout(PATIENCE, search).await;
        found.unwrap_or_else(|_| panic!("gave up waiting for {what}, but there was {others:#?}"))
    }

    pub async fn wait_for_link(&mut self, pc: PublicKey, wanted: LinkState) {
        let is_it = |event: &ConsoleEvent| {
            matches!(event, ConsoleEvent::Link { pc: whose, state, .. }
                if *whose == pc && *state == wanted)
        };
        self.wait_for(&format!("{wanted:?}"), is_it).await;
    }

    /// Breaks every connection, and waits until this PC has a new one. That one may be
    /// there before the old one has ended, so there isn't always news about the end.
    pub async fn reconnect(&mut self, pc: PublicKey) {
        while self.events.try_recv().is_ok() {}
        self.handle.reconnect();
        self.wait_for_link(pc, LinkState::Online).await;
    }

    /// Breaks every connection until something shows that there was none for a moment.
    /// Now and then the next one is there before the old one has ended.
    pub async fn break_links_until(&self, what: &str, check: impl Fn() -> bool) {
        let next = Cell::new(tokio::time::Instant::now());
        eventually(what, || {
            if tokio::time::Instant::now() >= next.get() {
                self.handle.reconnect();
                next.set(next.get() + Duration::from_secs(1));
            }
            check()
        })
        .await;
    }

    pub async fn next_picture(&mut self, stream: StreamId) -> (PublicKey, MediaPacket) {
        let search = async {
            loop {
                let (pc, packet) = self.pictures.recv().await.expect("the console stopped");
                if packet.stream == stream {
                    return (pc, packet);
                }
            }
        };
        timeout(PATIENCE, search).await.expect("gave up waiting for a picture")
    }
}

pub struct Student {
    pub node: Node,
    pub pc: Arc<SimulatedPc>,
    pub desk: DeskHandle,
    pub folder: TempDir,
    seed: u32,
    private: [u8; 32],
}

/// A student PC that is switched off.
pub struct Off {
    pub folder: TempDir,
    seed: u32,
    private: [u8; 32],
    port: u16,
}

impl Off {
    /// It comes back with the same key and at the same address.
    pub async fn switch_on(self) -> Student {
        let identity = Identity::from_private(self.private.into()).unwrap();
        Student::resume(self.folder, self.seed, identity, self.port).await
    }

    /// The same, after somebody has opened it and taken these parts out.
    pub async fn switch_on_without(self, which: impl Fn(&Part) -> bool) -> Student {
        let identity = Identity::from_private(self.private.into()).unwrap();
        let pc = SimulatedPc::new(self.seed);
        assert!(!pc.take_away(which).is_empty());
        let media = Capabilities::default();
        Student::open(pc, self.folder, self.seed, identity, self.port, media).await
    }
}

impl Student {
    pub async fn start(seed: u32, consoles: Vec<EnrolledConsole>) -> Self {
        Self::start_as(SimulatedPc::new(seed), seed, consoles, Capabilities::default()).await
    }

    pub async fn start_as(
        pc: SimulatedPc,
        seed: u32,
        consoles: Vec<EnrolledConsole>,
        media: Capabilities,
    ) -> Self {
        let folder = TempDir::new().unwrap();
        SettingsFile::new(folder.path().join("student.toml"))
            .save(&StudentSettings { consoles, ..StudentSettings::default() })
            .unwrap();
        Self::open(pc, folder, seed, Identity::generate().unwrap(), 0, media).await
    }

    pub async fn resume(folder: TempDir, seed: u32, identity: Identity, port: u16) -> Self {
        let pc = SimulatedPc::new(seed);
        Self::open(pc, folder, seed, identity, port, Capabilities::default()).await
    }

    async fn open(
        pc: SimulatedPc,
        folder: TempDir,
        seed: u32,
        identity: Identity,
        port: u16,
        media: Capabilities,
    ) -> Self {
        let pc = Arc::new(pc);
        let config = NodeConfig {
            name: format!("LAB-{seed:02}"),
            folder: folder.path().into(),
            listen: Some(SocketAddr::from(([127, 0, 0, 1], port))),
            media,
            dry_run: true,
            kind: Kind::Pc,
        };
        let desk = Desk::start(pc.clone());
        let private = *identity.private_bytes();
        let node = Node::start(config, identity, desk.clone(), pc.clone()).await.unwrap();
        Self { node, pc, desk, folder, seed, private }
    }

    pub async fn switch_off(self) -> Off {
        let Self { node, folder, seed, private, .. } = self;
        let port = node.address().port();
        node.stop().await;
        Off { folder, seed, private, port }
    }

    pub async fn sees(&self, what: &str, check: impl Fn(&Watching) -> bool) {
        eventually(what, || check(&self.pc.watching())).await;
    }

    pub fn address(&self) -> String {
        self.node.address().to_string()
    }

    pub fn settings(&self) -> StudentSettings {
        SettingsFile::new(self.folder.path().join("student.toml")).load().unwrap().value
    }
}

/// A teacher with one student who is connected already.
pub async fn connected(role: Role) -> (Teacher, Student, PublicKey) {
    let mut teacher = Teacher::start(None).await;
    let student = Student::start(1, vec![teacher.enrolment(role).into()]).await;
    let key = student.node.public_key();
    teacher.handle.add_by_address(student.address()).await.unwrap();
    teacher.wait_for_link(key, LinkState::Online).await;
    (teacher, student, key)
}
