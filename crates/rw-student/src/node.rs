//! Admits consoles to this PC, in whichever direction the network allows.

use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use rw_link::{Backoff, Identity, LinkSender, discover};
use rw_proto::{Capabilities, PublicKey, Workplace};
use rw_store::{SettingsFile, StoreError};
use tokio::{
    net::{TcpListener, TcpStream, UdpSocket},
    sync::{Semaphore, watch},
    task::JoinSet,
    time::timeout,
};

use crate::{
    DeskHandle, EnrolledConsole, Machine, SessionId, StudentSettings,
    caretaker::{Caretaker, CaretakerHandle},
    logbook::Logbook,
    notekeeper::{Allowed, Notekeeper, NotekeeperHandle},
    session,
    stocktaker::{Stocktaker, StocktakerHandle},
    warden::{Helpers, Warden, WardenHandle},
};

/// Connections that haven't proved who they are yet. Strangers can use up these
/// places, but no more than that.
const UNPROVEN_LIMIT: usize = 16;
const DIAL_LIMIT: Duration = Duration::from_secs(5);
const CLOSE_LIMIT: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum NodeError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("port {port} could not be opened: {source}")]
    Listen { port: u16, source: io::Error },
}

/// What a node speaks for.
#[derive(Clone, Debug, Default)]
pub enum Kind {
    #[default]
    Pc,
    /// A server that tells who works on it over Remote Desktop.
    Server(watch::Receiver<Vec<Workplace>>),
    /// The place of one of them. Only the server knows it.
    Workplace,
}

pub struct NodeConfig {
    /// How this PC introduces itself, normally the Windows computer name.
    pub name: String,
    /// Holds settings and the action log. On a real PC only administrators and
    /// the service can read it.
    pub folder: PathBuf,
    /// Overrides the address in the settings. Port 0 picks a free one.
    pub listen: Option<SocketAddr>,
    pub media: Capabilities,
    pub dry_run: bool,
    pub kind: Kind,
}

pub(crate) struct Shared {
    pub(crate) name: String,
    pub(crate) identity: Identity,
    pub(crate) desk: DeskHandle,
    pub(crate) caretaker: CaretakerHandle,
    pub(crate) warden: WardenHandle,
    pub(crate) notekeeper: NotekeeperHandle,
    pub(crate) stocktaker: StocktakerHandle,
    pub(crate) kind: Kind,
    pub(crate) log: Arc<Logbook>,
    pub(crate) media: Capabilities,
    pub(crate) dry_run: bool,
    file: SettingsFile<StudentSettings>,
    settings: Mutex<StudentSettings>,
    active: Mutex<HashMap<PublicKey, (SessionId, LinkSender)>>,
    next_session: AtomicU64,
}

impl Shared {
    fn settings(&self) -> MutexGuard<'_, StudentSettings> {
        self.settings.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn active(&self) -> MutexGuard<'_, HashMap<PublicKey, (SessionId, LinkSender)>> {
        self.active.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Deletes a used enrolment token from memory and disk.
    pub(crate) fn confirm(&self, key: &PublicKey) {
        let mut settings = self.settings();
        if settings.confirm(key)
            && let Err(error) = self.file.save(&settings)
        {
            tracing::error!(%error, "the used enrolment token could not be deleted");
        }
    }

    /// Registers a session and closes any older one from the same console, which
    /// is usually left over from a dropped network.
    pub(crate) fn begin(&self, key: &PublicKey, sender: &LinkSender) -> SessionId {
        let session = SessionId(self.next_session.fetch_add(1, Ordering::Relaxed));
        if let Some((_, old)) = self.active().insert(*key, (session, sender.clone())) {
            old.close();
        }
        session
    }

    pub(crate) fn finish(&self, key: &PublicKey, session: SessionId) {
        let mut active = self.active();
        if active.get(key).is_some_and(|(current, _)| *current == session) {
            active.remove(key);
        }
    }

    fn current(&self, key: &PublicKey) -> Option<LinkSender> {
        self.active().get(key).map(|(_, sender)| sender.clone())
    }
}

/// This PC's presence on the network.
pub struct Node {
    shared: Arc<Shared>,
    address: SocketAddr,
    tasks: JoinSet<()>,
}

impl Node {
    pub async fn start(
        config: NodeConfig,
        identity: Identity,
        desk: DeskHandle,
        machine: Arc<dyn Machine>,
    ) -> Result<Self, NodeError> {
        let file = SettingsFile::new(config.folder.join("student.toml"));
        let settings: StudentSettings = file.load()?.value;
        let log = Logbook::open(config.name.clone(), &config.folder.join("actions.redb"))?;
        let log = Arc::new(log);

        let wanted =
            config.listen.unwrap_or_else(|| SocketAddr::from(([0, 0, 0, 0], settings.port)));
        let failed = |source| NodeError::Listen { port: wanted.port(), source };
        let listener = TcpListener::bind(wanted).await.map_err(failed)?;
        let address = listener.local_addr().map_err(failed)?;

        let dialled: Vec<_> =
            settings.consoles.iter().filter(|c| !c.addresses.is_empty()).cloned().collect();
        let caretaker = Caretaker::start(Arc::clone(&machine), desk.clone(), Arc::clone(&log));
        let allowed =
            Allowed { most: settings.most_site_detail(), readers: settings.note_readers() };
        let notekeeper = Notekeeper::start(
            &config.folder,
            Arc::clone(&machine),
            desk.clone(),
            allowed,
            Arc::clone(&log),
        );
        let stocktaker =
            Stocktaker::start(&config.folder, Arc::clone(&machine), desk.clone(), Arc::clone(&log));
        let helpers = Helpers {
            machine,
            desk: desk.clone(),
            caretaker: caretaker.clone(),
            log: Arc::clone(&log),
        };
        let shared = Arc::new(Shared {
            name: config.name,
            identity,
            caretaker,
            warden: Warden::start(config.folder.join("rules.toml"), helpers),
            notekeeper,
            stocktaker,
            kind: config.kind,
            desk,
            log,
            media: config.media,
            dry_run: config.dry_run,
            file,
            settings: Mutex::new(settings),
            active: Mutex::default(),
            next_session: AtomicU64::new(1),
        });
        let mut tasks = JoinSet::new();
        tasks.spawn(listen(Arc::clone(&shared), listener));
        // The console then has to know this PC's address, but nothing else changes.
        match UdpSocket::bind(address).await {
            _ if matches!(shared.kind, Kind::Workplace) => {}
            Ok(socket) => {
                let shared = Arc::clone(&shared);
                let name = shared.name.clone();
                tasks.spawn(discover::answer(socket, name, address.port(), move |key| {
                    shared.settings().console(key).is_some()
                }));
            }
            Err(error) => tracing::warn!(%error, "this PC can't be found by searching"),
        }
        for console in dialled {
            tasks.spawn(keep_dialling(Arc::clone(&shared), console));
        }
        Ok(Self { shared, address, tasks })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn public_key(&self) -> PublicKey {
        self.shared.identity.public()
    }

    /// Ends every connection, stops accepting new ones, and waits until
    /// everything is written to disk.
    pub async fn stop(mut self) {
        for (_, sender) in self.shared.active().values() {
            sender.close();
        }
        self.tasks.shutdown().await;
        let log = self.shared.log.whole();
        drop(self);
        released(log).await;
    }
}

/// Waits until everybody has let go of the action log. It is then on disk and can be
/// opened again.
async fn released(log: Weak<()>) {
    let end = Instant::now() + CLOSE_LIMIT;
    while log.strong_count() > 0 {
        if Instant::now() >= end {
            tracing::warn!("something is still running after closing");
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn listen(shared: Arc<Shared>, listener: TcpListener) {
    let places = Arc::new(Semaphore::new(UNPROVEN_LIMIT));
    let mut sessions = JoinSet::new();
    loop {
        while sessions.try_join_next().is_some() {}
        let Ok(place) = Arc::clone(&places).acquire_owned().await else {
            return;
        };
        match listener.accept().await {
            Ok((stream, from)) => {
                let shared = Arc::clone(&shared);
                sessions.spawn(async move {
                    let _ = stream.set_nodelay(true);
                    let secured = rw_link::accept(stream, &shared.identity).await;
                    let Ok(secured) = secured else { return };
                    let known = shared.settings().console(&secured.peer()).cloned();
                    match known {
                        Some(console) => {
                            drop(place);
                            session::serve(shared, secured, console).await;
                        }
                        None => {
                            tracing::warn!(%from, peer = ?secured.peer(), "refused a console that isn't enrolled");
                            session::turn_away(secured).await;
                            drop(place);
                        }
                    }
                });
            }
            Err(error) => {
                tracing::warn!(%error, "a connection could not be accepted");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

/// Stays connected to a console that can't reach this PC by itself.
async fn keep_dialling(shared: Arc<Shared>, console: EnrolledConsole) {
    let mut backoff = Backoff::default();
    loop {
        // The console may have connected to us in the meantime.
        if let Some(current) = shared.current(&console.key) {
            current.closed().await;
        }
        for address in &console.addresses {
            let Ok(Ok(stream)) = timeout(DIAL_LIMIT, TcpStream::connect(address.as_str())).await
            else {
                continue;
            };
            let _ = stream.set_nodelay(true);
            match rw_link::connect(stream, &shared.identity, Some(&console.key)).await {
                Ok(secured) => {
                    // Read it again: the token may have been used since we started.
                    let Some(console) = shared.settings().console(&console.key).cloned() else {
                        return;
                    };
                    backoff.reset();
                    session::serve(Arc::clone(&shared), secured, console).await;
                    break;
                }
                Err(error) => tracing::warn!(%error, address, "could not reach the console"),
            }
        }
        tokio::time::sleep(backoff.next_delay()).await;
    }
}
