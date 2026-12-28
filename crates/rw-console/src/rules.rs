//! The rules that a teacher has written, and getting them to the PCs.
//!
//! Once rules have arrived, the PC keeps them by itself. A PC that is away gets them
//! when it comes back.

use std::sync::Arc;

use jiff::{Timestamp, tz::TimeZone};
use rw_policy::{
    apps::{AppPattern, AppPolicy, ListMode},
    limits::{DailyLimit, LimitAction},
    password::HashedPassword,
    ruleset::{DeviceRules, RuleSet, SoundRule},
    sites::{OnBlock, SitePolicy},
};
use rw_proto::{Command, PublicKey, Refusal, Rules, RulesCommand};
use serde::{Deserialize, Serialize};

use crate::{ConsoleEvent, ConsoleHandle, RequestError, console::Shared};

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

    /// A number that no set has yet.
    pub fn free_id(&self) -> u64 {
        self.sets.iter().map(|set| set.id).max().unwrap_or(0) + 1
    }

    pub fn waiting_for(&self, pc: &PublicKey) -> Option<&RulesOrder> {
        self.waiting.iter().find(|waiting| waiting.pc == *pc).map(|waiting| &waiting.order)
    }

    fn command(&self, order: &RulesOrder) -> Option<RulesCommand> {
        Some(match order {
            RulesOrder::TakeAway => RulesCommand::TakeAway,
            RulesOrder::Use { set, until } => {
                let zone = TimeZone::system();
                RulesCommand::Use(Box::new(Rules {
                    set: self.set(*set)?.clone(),
                    time_zone: zone.iana_name().unwrap_or("UTC").to_owned(),
                    until: *until,
                    password: self.password.clone(),
                }))
            }
        })
    }

    fn is_over(order: &RulesOrder, now: Timestamp) -> bool {
        matches!(order, RulesOrder::Use { until: Some(until), .. } if *until <= now.as_second())
    }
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
        Self { sets: vec![exam, no_games, quiet, one_hour], password: None, waiting: Vec::new() }
    }
}

impl Shared {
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
            let command = settings.rules.command(&order).filter(|_| !is_over);
            (order, command)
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
    /// Sees to it that a PC follows this order, now or when it comes back. The order
    /// is on its way when this returns.
    pub fn order_rules(
        &self,
        pc: &PublicKey,
        order: RulesOrder,
    ) -> impl Future<Output = Result<Delivery, RequestError>> + Send + use<> {
        let shared = Arc::clone(&self.shared);
        let command = shared.settings().rules.command(&order);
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
