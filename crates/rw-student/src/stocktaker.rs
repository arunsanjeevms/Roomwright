//! Looks regularly whether everything that belongs to this PC is still there.
//!
//! That goes on without a connection, so nobody has to be at a console when something
//! is taken away, and the PC itself remembers when it was last there.

use std::{path::Path, sync::Arc, time::Duration};

use rw_proto::{EquipmentCommand, EquipmentState, LastUser, Part, Refusal, Reply};
use rw_store::{SettingsFile, StoreError};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::spawn_blocking,
    time::{Instant, sleep_until},
};

use crate::{
    DeskHandle, Machine,
    desk::{Answering, Running},
    logbook::Logbook,
    stock::{Moment, Stock},
};

const FILE: &str = "equipment.toml";
const LOOK_EVERY: Duration = Duration::from_secs(20);
/// While something seems to be gone.
const LOOK_AGAIN: Duration = Duration::from_secs(5);
/// How far back the time may be at which everything was last there, after a power cut.
const SAVE_EVERY: Duration = Duration::from_secs(5 * 60);

struct Errand {
    from: String,
    command: EquipmentCommand,
    reply: Answering,
}

#[derive(Clone)]
pub(crate) struct StocktakerHandle {
    errands: mpsc::Sender<Errand>,
    state: watch::Receiver<EquipmentState>,
}

impl StocktakerHandle {
    pub(crate) async fn start_command(
        &self,
        from: String,
        command: EquipmentCommand,
    ) -> Result<Running, Refusal> {
        let (reply, answer) = oneshot::channel();
        let sent = self.errands.send(Errand { from, command, reply }).await;
        sent.map_err(|_| Refusal::Failed("this PC's service is stopping".into()))?;
        Ok(Running(answer))
    }

    pub(crate) fn state(&self) -> watch::Receiver<EquipmentState> {
        self.state.clone()
    }
}

pub(crate) struct Stocktaker {
    machine: Arc<dyn Machine>,
    desk: DeskHandle,
    file: SettingsFile<Stock>,
    /// `None` if it can't be read. Beginning a new one would hide what has gone missing.
    stock: Option<Stock>,
    problem: Option<String>,
    save_at: Instant,
    state: watch::Sender<EquipmentState>,
    /// Whoever stops this PC's service waits for everyone who holds this, and then the
    /// list is on disk.
    _logbook: Arc<Logbook>,
}

impl Stocktaker {
    /// Starts it with the list in this folder. It stops when every handle is gone.
    pub(crate) fn start(
        folder: &Path,
        machine: Arc<dyn Machine>,
        desk: DeskHandle,
        logbook: Arc<Logbook>,
    ) -> StocktakerHandle {
        let file = SettingsFile::<Stock>::new(folder.join(FILE));
        let (stock, problem) = match file.load() {
            Ok(loaded) => (Some(loaded.value), None),
            Err(error) => {
                tracing::error!(%error, "the list of what belongs to this PC");
                (None, Some(format!("The list of what belongs to this PC can't be read: {error}")))
            }
        };
        let first = stock.clone().unwrap_or_default().state(problem.clone());
        let (publish, state) = watch::channel(first);
        let (errands, inbox) = mpsc::channel(16);
        let taker = Self {
            machine,
            desk,
            file,
            stock,
            problem,
            save_at: Instant::now(),
            state: publish,
            _logbook: logbook,
        };
        tokio::spawn(taker.work(inbox));
        StocktakerHandle { errands, state }
    }

    fn now(&self) -> Moment {
        let (clock, ms) = self.machine.clock();
        Moment { clock: clock.as_millisecond(), ms }
    }

    async fn work(mut self, mut inbox: mpsc::Receiver<Errand>) {
        let mut look_at = Instant::now();
        loop {
            tokio::select! {
                errand = inbox.recv() => match errand {
                    Some(errand) => self.take_on(errand).await,
                    None => break,
                },
                () = sleep_until(look_at), if self.stock.is_some() => {
                    self.look().await;
                }
            }
            let in_doubt = self.stock.as_ref().is_some_and(Stock::is_in_doubt);
            look_at = Instant::now() + if in_doubt { LOOK_AGAIN } else { LOOK_EVERY };
        }
        self.look().await;
        self.save().await;
    }

    async fn take_on(&mut self, errand: Errand) {
        let Errand { from, command, reply } = errand;
        // Nobody should add something that has just been unplugged.
        self.look().await;
        let now = self.now();
        let result = match &mut self.stock {
            None => Err(Refusal::Failed(self.problem.clone().unwrap_or_default())),
            Some(stock) => {
                match &command {
                    EquipmentCommand::Look => {}
                    EquipmentCommand::Add(parts) => stock.add(parts, &from, now),
                    EquipmentCommand::Remove(parts) => stock.remove(parts, &from, now),
                    EquipmentCommand::AsItIs => stock.as_it_is(&from, now),
                }
                if command != EquipmentCommand::Look {
                    self.save().await;
                }
                self.publish();
                Ok(Reply::Done)
            }
        };
        let _ = reply.send(result);
    }

    async fn look(&mut self) {
        if self.stock.is_none() {
            return;
        }
        let machine = Arc::clone(&self.machine);
        let Ok(found) = spawn_blocking(move || machine.equipment()).await else {
            tracing::error!("this PC couldn't look at its hardware");
            return;
        };
        let (now, user) = (self.now(), self.desk.status().borrow().user.clone());
        let Some(stock) = &mut self.stock else { return };
        let is_news = stock.take_in(found, user.as_deref(), now);
        if is_news || Instant::now() >= self.save_at {
            self.save().await;
        }
        self.publish();
    }

    async fn save(&mut self) {
        let Some(stock) = self.stock.clone() else { return };
        let file = self.file.clone();
        let saved = spawn_blocking(move || file.save(&stock).map_err(|error| error.to_string()));
        let problem = saved.await.unwrap_or_else(|error| Err(error.to_string())).err();
        self.problem = problem.map(|error| {
            tracing::error!(error, "the list of what belongs to this PC");
            format!("The list of what belongs to this PC can't be saved: {error}")
        });
        self.save_at = Instant::now() + SAVE_EVERY;
    }

    fn publish(&self) {
        let Some(stock) = &self.stock else { return };
        let state = stock.state(self.problem.clone());
        self.state.send_if_modified(|current| {
            let is_new = *current != state;
            if is_new {
                *current = state;
            }
            is_new
        });
    }
}

/// Makes a folder look as if a PC had kept its list since this time, and had been
/// switched off when this user was last there. For made-up PCs, before they are switched
/// on.
pub fn leave_list(
    folder: &Path,
    since: i64,
    parts: Vec<Part>,
    last_user: LastUser,
) -> Result<(), StoreError> {
    SettingsFile::new(folder.join(FILE)).save(&Stock::kept_since(since, parts, last_user))
}
