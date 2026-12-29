//! The rules that a teacher has written, and getting them to the PCs.
//!
//! Once rules have arrived, the PC keeps them by itself. A PC that is away gets them
//! when it comes back, and so it does with every later change to them.

use std::sync::Arc;

use jiff::{Timestamp, tz::TimeZone};
use rw_link::LinkError;
use rw_policy::{
    apps::{AppPattern, AppPolicy, ListMode},
    limits::{DailyLimit, LimitAction},
    password::HashedPassword,
    ruleset::{DeviceRules, RuleSet, SoundRule},
    sites::{OnBlock, SitePolicy},
};
use rw_proto::{Command, PublicKey, Refusal, Rules, RulesCommand, RulesState, RulesVersion};
use rw_store::StoreError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    ConsoleError, ConsoleEvent, ConsoleHandle, RequestError,
    console::{Shared, lock},
};

/// Everything about rules that this console keeps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RulesSettings {
    pub sets: Vec<RuleSet>,
    /// With it, a teacher gives more time at a student's PC. It goes along with
    /// every set.
    pub password: Option<HashedPassword>,
    /// What PCs hear when they come back.
    pub waiting: Vec<WaitingOrder>,
    /// Which rules are ours. Without one it's this console's key, but teachers who share
    /// a console have rules of their own.
    pub library: Option<PublicKey>,
}

/// Something to do about the rules of a PC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RulesOrder {
    /// The set with this number, as it is when the PC gets it.
    Use {
        set: u64,
        /// When the rules go away by themselves, in seconds since 1970.
        until: Option<i64>,
    },
    TakeAway,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingOrder {
    pub pc: PublicKey,
    pub order: RulesOrder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Done,
    /// The PC is away. It hears of it when it's back.
    Later,
}

impl RulesSettings {
    pub fn set(&self, id: u64) -> Option<&RuleSet> {
        self.sets.iter().find(|set| set.id == id)
    }

    /// A number that no set has or ever had. A PC may still use one that has been
    /// deleted here.
    pub fn new_id(&self) -> u64 {
        let highest = self.sets.iter().map(|set| set.id).max().unwrap_or(0);
        let now = u64::try_from(Timestamp::now().as_microsecond()).unwrap_or(0);
        now.max(highest + 1)
    }

    pub fn waiting_for(&self, pc: &PublicKey) -> Option<&RulesOrder> {
        self.waiting.iter().find(|waiting| waiting.pc == *pc).map(|waiting| &waiting.order)
    }

    /// A set as it goes to the PCs.
    fn rules(&self, library: PublicKey, id: u64, until: Option<i64>) -> Option<Box<Rules>> {
        let set = self.set(id)?.clone();
        let password = self.password.clone();
        Some(Box::new(Rules {
            library,
            edition: edition(&set, password.as_ref()),
            set,
            time_zone: TimeZone::system().iana_name().unwrap_or("UTC").to_owned(),
            until,
            password,
        }))
    }

    fn command(&self, library: PublicKey, order: &RulesOrder) -> Option<RulesCommand> {
        Some(match order {
            RulesOrder::TakeAway => RulesCommand::TakeAway,
            RulesOrder::Use { set, until } => RulesCommand::Use(self.rules(library, *set, *until)?),
        })
    }

    fn is_over(order: &RulesOrder, now: Timestamp) -> bool {
        matches!(order, RulesOrder::Use { until: Some(until), .. } if *until <= now.as_second())
    }
}

/// The same for the same rules, and nearly always another one after a change.
fn edition(set: &RuleSet, password: Option<&HashedPassword>) -> u32 {
    let bytes = rw_proto::encode(&(set, password)).unwrap_or_default();
    let hash: [u8; 32] = Sha256::digest(&bytes).into();
    let [a, b, c, d, ..] = hash;
    u32::from_be_bytes([a, b, c, d])
}

/// A few to start with. They can be changed and deleted like any others.
impl Default for RulesSettings {
    fn default() -> Self {
        let named = |id, name: &str| RuleSet { id, name: name.into(), ..RuleSet::default() };
        let muted = Some(SoundRule { muted: true, volume_percent: None });
        let exam = RuleSet {
            block_internet: true,
            devices: DeviceRules {
                block_usb_storage: true,
                block_optical: true,
                block_printing: true,
                block_task_manager: true,
            },
            sound: muted,
            ..named(1, "Exam")
        };
        let games =
            ["steam.exe", "EpicGamesLauncher.exe", "RobloxPlayerBeta.exe", "Minecraft*.exe"];
        let no_games = RuleSet {
            apps: AppPolicy {
                mode: ListMode::BlockListed,
                patterns: games.iter().filter_map(|name| AppPattern::parse(name).ok()).collect(),
            },
            sites: SitePolicy {
                keywords: vec!["games".into()],
                on_block: OnBlock::ShowNotice("Games can wait until after the lesson.".into()),
                ..SitePolicy::default()
            },
            ..named(2, "No games")
        };
        let quiet = RuleSet { sound: muted, ..named(3, "Quiet") };
        let one_hour = RuleSet {
            limit: Some(DailyLimit {
                minutes: 60,
                countdown_secs: 60,
                warning: Some("Please finish and save your work.".into()),
                action: LimitAction::Lock,
                include_admins: false,
            }),
            ..named(4, "One hour a day")
        };
        Self {
            sets: vec![exam, no_games, quiet, one_hour],
            password: None,
            waiting: Vec::new(),
            library: None,
        }
    }
}

impl Shared {
    /// Takes in how things stand with the rules of a PC.
    pub(crate) fn heard_about_rules(self: &Arc<Self>, pc: PublicKey, state: RulesState) {
        lock(&self.in_place).insert(pc, state.clone());
        self.emit(ConsoleEvent::Rules { pc, state });
        self.update_rules(&pc);
    }

    /// Gives a PC the rules that have been changed since it got them from here.
    fn update_rules(self: &Arc<Self>, pc: &PublicKey) {
        let Some(session) = self.sessions().get(pc).cloned() else { return };
        let library = self.library();
        for version in self.rules_of(pc).filter(|version| version.library == library) {
            let latest = self.settings().rules.rules(library, version.id, None);
            let changed = latest.filter(|rules| rules.edition != version.edition);
            if let Some(rules) = changed.filter(|rules| session.will_hear_of(rules)) {
                self.send(pc, &Command::Rules(RulesCommand::Update(rules)));
            }
        }
    }

    fn library(&self) -> PublicKey {
        self.settings().rules.library.unwrap_or_else(|| self.identity.public())
    }

    /// The rules in place on a PC, and the ones that apply again after them.
    fn rules_of(&self, pc: &PublicKey) -> impl Iterator<Item = RulesVersion> + use<> {
        let rules = lock(&self.in_place).get(pc).and_then(|state| state.rules.clone());
        rules.into_iter().flat_map(|rules| rules.versions())
    }

    fn update_everyone(self: &Arc<Self>) {
        let connected: Vec<PublicKey> = self.sessions().keys().copied().collect();
        for pc in &connected {
            self.update_rules(pc);
        }
    }

    /// Keeps an order for a PC that is away, or forgets the one it had.
    fn keep_order(&self, pc: &PublicKey, order: Option<RulesOrder>) {
        if order.is_none() && self.settings().rules.waiting_for(pc).is_none() {
            return;
        }
        let changed = self.change(|settings| {
            let waiting = &mut settings.rules.waiting;
            waiting.retain(|waiting| waiting.pc != *pc);
            waiting.extend(order.map(|order| WaitingOrder { pc: *pc, order }));
        });
        if let Err(error) = changed {
            tracing::error!(%error, "an order about rules could not be saved");
        }
    }

    /// Tells a PC that has come back what it missed.
    pub(crate) fn ask_for_rules(self: &Arc<Self>, pc: &PublicKey) {
        let (order, command) = {
            let settings = self.settings();
            let Some(order) = settings.rules.waiting_for(pc).cloned() else { return };
            let is_over = RulesSettings::is_over(&order, Timestamp::now());
            let command = settings.rules.command(self.identity.public(), &order);
            (order, command.filter(|_| !is_over))
        };
        let Some(command) = command else {
            // They were deleted, or would have ended by now.
            return self.keep_order(pc, None);
        };
        let command = Command::Rules(command);
        let Some(session) = self.sessions().get(pc).cloned() else { return };
        let submitted = session.submit(&command);
        let (shared, pc) = (Arc::clone(self), *pc);
        self.runtime.spawn(async move {
            let result = session.finish(&shared, submitted).await;
            if matches!(result, Err(RequestError::Offline | RequestError::TimedOut)) {
                return;
            }
            // Unless the teacher has thought of something else in the meantime.
            if shared.settings().rules.waiting_for(&pc) == Some(&order) {
                shared.keep_order(&pc, None);
            }
            if let Err(error) = result {
                let (action, reason) = (command.audit_name(), error.to_string());
                shared.emit(ConsoleEvent::Failed { pc, action, reason });
            }
        });
    }
}

impl ConsoleHandle {
    /// How things stood with the rules of a PC when it was last heard of. It keeps
    /// them while it is away.
    pub fn rules(&self, pc: &PublicKey) -> RulesState {
        lock(&self.shared.in_place).get(pc).cloned().unwrap_or_default()
    }

    /// Every PC that has these rules, whether they apply now or again later.
    pub fn who_has_rules(&self, id: u64) -> Vec<PublicKey> {
        let library = self.shared.library();
        let mut pcs: Vec<PublicKey> = lock(&self.shared.in_place).keys().copied().collect();
        pcs.retain(|pc| {
            let mut versions = self.shared.rules_of(pc);
            versions.any(|version| (version.library, version.id) == (library, id))
        });
        pcs
    }

    /// Keeps these rules, in place of those with the same number. New ones have 0 and
    /// get one. PCs that have them hear of the change now, or when they are back.
    pub fn save_rules(&self, mut set: RuleSet) -> Result<u64, StoreError> {
        let id = self.shared.change(|settings| {
            if set.id == 0 {
                set.id = settings.rules.new_id();
            }
            let (id, sets) = (set.id, &mut settings.rules.sets);
            match sets.iter_mut().find(|old| old.id == id) {
                Some(old) => *old = set,
                None => sets.push(set),
            }
            id
        })?;
        self.shared.update_everyone();
        Ok(id)
    }

    /// PCs that have these rules keep them until somebody takes them away. Those that
    /// were still to get them don't.
    pub fn delete_rules(&self, id: u64) -> Result<(), StoreError> {
        let uses = |order: &RulesOrder| matches!(order, RulesOrder::Use { set, .. } if *set == id);
        self.shared.change(|settings| {
            settings.rules.sets.retain(|set| set.id != id);
            settings.rules.waiting.retain(|waiting| !uses(&waiting.order));
        })
    }

    /// Sets the password with which a teacher gives more time at a student's PC, for
    /// all rules at once. Without one, that only works from here. This takes a moment
    /// on purpose.
    pub fn set_rules_password(&self, password: Option<&str>) -> Result<(), ConsoleError> {
        let new = |password: &str| {
            let mut salt = [0; 16];
            getrandom::fill(&mut salt).map_err(|_| LinkError::NoRandomness)?;
            Ok::<_, ConsoleError>(HashedPassword::new(password, salt)?)
        };
        let password = password.map(new).transpose()?;
        self.shared.change(|settings| settings.rules.password = password)?;
        self.shared.update_everyone();
        Ok(())
    }

    /// Sees to it that a PC follows this order, now or when it comes back. The order
    /// is on its way when this returns.
    pub fn order_rules(
        &self,
        pc: &PublicKey,
        order: RulesOrder,
    ) -> impl Future<Output = Result<Delivery, RequestError>> + Send + use<> {
        let shared = Arc::clone(&self.shared);
        let library = shared.library();
        let command = shared.settings().rules.command(library, &order);
        // Whatever it was, this takes its place.
        shared.keep_order(pc, None);
        let request = command.map(|command| self.request(pc, Command::Rules(command)));
        let pc = *pc;
        async move {
            let Some(request) = request else {
                return Err(Refusal::Failed("these rules have been deleted".into()).into());
            };
            match request.await {
                Ok(_) => Ok(Delivery::Done),
                Err(RequestError::Offline | RequestError::TimedOut) => {
                    shared.keep_order(&pc, Some(order));
                    // It may have come back just now.
                    shared.ask_for_rules(&pc);
                    Ok(Delivery::Later)
                }
                Err(error) => Err(error),
            }
        }
    }

    /// Forgets what a PC that is away would have heard about rules.
    pub fn forget_order(&self, pc: &PublicKey) {
        self.shared.keep_order(pc, None);
    }
}
