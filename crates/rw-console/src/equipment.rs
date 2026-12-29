//! The hardware of every PC, as far as this console has heard of it.
//!
//! Each PC looks after its own. What it says is kept here as well, because the PC may be
//! the very thing that is missing.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use jiff::Timestamp;
use rw_proto::{EquipmentState, Loss, Part, PublicKey};
use rw_store::{EquipmentBook, KnownEquipment, StoreError};

use crate::{
    ConsoleEvent, ConsoleHandle,
    console::{Shared, lock},
};

/// How far back the time may be at which a PC was last connected, after a power cut.
const NOTE_EVERY: Duration = Duration::from_secs(5 * 60);

pub(crate) struct Stockroom {
    book: EquipmentBook,
    known: Mutex<HashMap<PublicKey, KnownEquipment>>,
}

impl Stockroom {
    pub(crate) fn open(path: &Path) -> Result<Self, StoreError> {
        let (book, known) = EquipmentBook::open(path)?;
        Ok(Self { book, known: Mutex::new(known) })
    }

    /// Takes in what a PC says. Returns what is missing since it was last heard of.
    fn take_in(&self, pc: PublicKey, state: EquipmentState) -> Vec<(Part, Loss)> {
        let mut known = lock(&self.known);
        let before = known.get(&pc);
        let state = match (state.since, before) {
            // It can't read its own list. What it said before is worth more than nothing.
            (None, Some(before)) => {
                EquipmentState { problem: state.problem, ..before.state.clone() }
            }
            _ => state,
        };
        let before: HashSet<_> = before.into_iter().flat_map(|it| it.state.missing()).collect();
        let lost = state.missing().filter(|lost| !before.contains(lost));
        let lost = lost.map(|(part, loss)| (part.clone(), loss.clone())).collect();
        let latest = KnownEquipment { heard: Timestamp::now().as_millisecond(), state };
        known.insert(pc, latest.clone());
        self.book.write(pc, Some(latest));
        lost
    }

    /// This PC was connected until now.
    pub(crate) fn was_here(&self, pc: &PublicKey) {
        if let Some(known) = lock(&self.known).get_mut(pc) {
            known.heard = Timestamp::now().as_millisecond();
            self.book.write(*pc, Some(known.clone()));
        }
    }

    pub(crate) fn forget(&self, pc: &PublicKey) {
        if lock(&self.known).remove(pc).is_some() {
            self.book.write(*pc, None);
        }
    }
}

impl Shared {
    /// Notes now and then which PCs are connected, until the console closes.
    pub(crate) fn keep_equipment(self: &Arc<Self>) {
        let shared = Arc::downgrade(self);
        self.runtime.spawn(async move {
            loop {
                tokio::time::sleep(NOTE_EVERY).await;
                let Some(shared) = shared.upgrade().filter(|shared| !shared.is_closing()) else {
                    return;
                };
                shared.note_who_is_here();
            }
        });
    }

    pub(crate) fn note_who_is_here(&self) {
        let connected: Vec<PublicKey> = self.sessions().keys().copied().collect();
        for pc in &connected {
            self.stockroom.was_here(pc);
        }
    }

    pub(crate) fn heard_about_equipment(&self, pc: PublicKey, state: EquipmentState) {
        let lost = self.stockroom.take_in(pc, state);
        self.emit(ConsoleEvent::Equipment { pc, lost });
    }
}

impl ConsoleHandle {
    /// What is known about the hardware of a PC, also if it is away.
    pub fn equipment(&self, pc: &PublicKey) -> Option<KnownEquipment> {
        lock(&self.shared.stockroom.known).get(pc).cloned()
    }

    /// Hands over what is known about each PC, without copying it.
    pub fn each_equipment(&self, mut take: impl FnMut(&PublicKey, &KnownEquipment)) {
        for (pc, known) in &*lock(&self.shared.stockroom.known) {
            take(pc, known);
        }
    }
}
