//! What is happening to a PC's power, as far as this console knows.

use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use rw_proto::{PowerAction, PowerState};

use crate::{app::capital, room::clock};

/// Windows closes one program after the other, so a PC may still be there for a
/// while after its countdown.
const GOING: SignedDuration = SignedDuration::from_mins(5);
/// A PC that was woken or restarted should be back after this time.
const COMING: SignedDuration = SignedDuration::from_mins(5);
/// The PC's clock and ours don't start a countdown in the same moment.
const TOLERANCE: SignedDuration = SignedDuration::from_secs(3);

/// Why a PC isn't there, if someone wanted it that way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Away {
    Off,
    Asleep,
    Starting,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PcPower {
    /// The countdown that is running, and when it ends.
    leaving: Option<(PowerAction, Timestamp)>,
    /// The same, but it also counts after the PC has stopped talking about it.
    asked: Option<(PowerAction, Timestamp)>,
    /// How the PC was switched off, if someone did that on purpose, and when.
    gone: Option<(PowerAction, Timestamp)>,
    woken: Option<Timestamp>,
}

impl PcPower {
    pub fn heard(&mut self, state: &PowerState, now: Timestamp) {
        match state {
            PowerState::Leaving { action, seconds } => {
                let at = now + SignedDuration::from_secs(i64::from(*seconds));
                self.leaving = Some((*action, at));
                self.asked = self.leaving;
            }
            PowerState::Staying => {
                self.leaving = None;
                // Before the time is up, someone has called it off.
                self.asked = self.asked.filter(|(_, at)| now >= *at - TOLERANCE);
            }
            PowerState::Stuck { .. } => (self.leaving, self.asked) = (None, None),
        }
    }

    pub fn connected(&mut self) {
        *self = Self::default();
    }

    pub fn lost(&mut self, now: Timestamp) {
        let is_why = |(action, at): &(PowerAction, Timestamp)| {
            !action.is_personal() && now >= *at - TOLERANCE && now <= *at + GOING
        };
        let gone = self.asked.filter(is_why).map(|(action, _)| (action, now));
        *self = Self { gone, ..Self::default() };
    }

    pub fn woken(&mut self, now: Timestamp) {
        self.woken = Some(now);
    }

    /// The action that a countdown leads to, and how many seconds are left.
    pub fn countdown(&self, now: Timestamp) -> Option<(PowerAction, u32)> {
        let (action, at) = self.leaving?;
        // The last second counts as a whole one.
        let left = (at.duration_since(now).as_millis() + 999) / 1000;
        Some((action, u32::try_from(left).unwrap_or(0)))
    }

    /// Whether what it says about itself changes as time goes by.
    pub fn is_counting(&self) -> bool {
        self.leaving.is_some() || self.woken.is_some()
    }

    /// `None` if somebody has to find out why this PC isn't there.
    pub fn away(&self, now: Timestamp) -> Option<Away> {
        if self.woken.is_some_and(|at| now <= at + COMING) {
            return Some(Away::Starting);
        }
        match self.gone? {
            (PowerAction::Restart, at) => (now <= at + COMING).then_some(Away::Starting),
            (PowerAction::Sleep | PowerAction::Hibernate, _) => Some(Away::Asleep),
            _ => Some(Away::Off),
        }
    }

    /// One line about a PC that is off or about to be, unless there is nothing to
    /// say about its power.
    pub fn note(&self, now: Timestamp, zone: &TimeZone) -> Option<String> {
        if let Some((action, seconds)) = self.countdown(now) {
            return Some(match seconds {
                0 => capital(under_way(action)),
                seconds => format!("{} in {}", capital(soon(action).0), countdown(seconds)),
            });
        }
        if self.woken.is_some_and(|at| now <= at + COMING) {
            return Some("Waking up".into());
        }
        let (action, at) = self.gone?;
        let at_time = clock(at, zone);
        Some(match action {
            PowerAction::Restart if now <= at + COMING => "Restarting".into(),
            PowerAction::Restart => format!("Restarting since {at_time}"),
            PowerAction::Sleep | PowerAction::Hibernate => format!("Asleep since {at_time}"),
            _ => format!("Shut down at {at_time}"),
        })
    }
}

/// What one PC does soon, and what several do.
fn soon(action: PowerAction) -> (&'static str, &'static str) {
    match action {
        PowerAction::ShutDown => ("shuts down", "shut down"),
        PowerAction::Restart => ("restarts", "restart"),
        PowerAction::Sleep => ("goes to sleep", "go to sleep"),
        PowerAction::Hibernate => ("hibernates", "hibernate"),
        PowerAction::SignOut => ("signs out", "sign out"),
        PowerAction::Lock => ("locks", "lock"),
    }
}

pub fn under_way(action: PowerAction) -> &'static str {
    match action {
        PowerAction::ShutDown => "shutting down",
        PowerAction::Restart => "restarting",
        PowerAction::Sleep => "going to sleep",
        PowerAction::Hibernate => "hibernating",
        PowerAction::SignOut => "signing out",
        PowerAction::Lock => "locking",
    }
}

pub fn countdown(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// The bar about every PC that is about to be switched off or left, such as
/// "Priya's PC", and whether it can still be called off. Empty if there are none.
pub fn in_words(leaving: &[(String, PowerAction, u32)]) -> (String, bool) {
    let Some((pc, action, _)) = leaving.first() else { return Default::default() };
    let count = leaving.len();
    let is_same = leaving.iter().all(|(_, other, _)| other == action);
    let waiting = leaving.iter().map(|(_, _, seconds)| *seconds).filter(|seconds| *seconds > 0);
    let Some(first) = waiting.min() else {
        let text = match count {
            1 => format!("{pc} is {}", under_way(*action)),
            _ if is_same => format!("{count} PCs are {}", under_way(*action)),
            _ => format!("{count} PCs are being switched off or left"),
        };
        return (text, false);
    };
    let left = countdown(first);
    let text = match count {
        1 => format!("{pc} {} in {left}", soon(*action).0),
        // They were all asked at once, but don't all answer at once.
        _ if is_same && leaving.iter().all(|(_, _, seconds)| *seconds <= first + 2) => {
            format!("{count} PCs {} in {left}", soon(*action).1)
        }
        _ if is_same => format!("{count} PCs {} soon, the first in {left}", soon(*action).1),
        _ => format!("{count} PCs are about to be switched off or left, the first in {left}"),
    };
    (text, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: Timestamp = Timestamp::UNIX_EPOCH;

    fn at(seconds: i64) -> Timestamp {
        START + SignedDuration::from_secs(seconds)
    }

    fn leaving(action: PowerAction, seconds: u32) -> PcPower {
        let mut power = PcPower::default();
        power.heard(&PowerState::Leaving { action, seconds }, START);
        power
    }

    fn note(power: &PcPower, seconds: i64) -> Option<String> {
        power.note(at(seconds), &TimeZone::UTC)
    }

    #[test]
    fn a_countdown_ends_with_a_pc_that_is_off_on_purpose() {
        let mut power = leaving(PowerAction::ShutDown, 90);
        assert_eq!(note(&power, 0).unwrap(), "Shuts down in 1:30");
        assert_eq!(note(&power, 85).unwrap(), "Shuts down in 0:05");
        assert_eq!(note(&power, 95).unwrap(), "Shutting down");
        // Windows takes its time, and the PC has nothing more to say about it.
        power.heard(&PowerState::Staying, at(110));
        assert_eq!(note(&power, 111), None);
        power.lost(at(120));
        assert_eq!(power.away(at(5000)), Some(Away::Off));
        assert_eq!(note(&power, 5000).unwrap(), "Shut down at 00:02");
        power.woken(at(5000));
        assert_eq!(power.away(at(5010)), Some(Away::Starting));
        assert_eq!(note(&power, 5010).unwrap(), "Waking up");
        assert_eq!(power.away(at(9000)), Some(Away::Off));
        assert_eq!(note(&power, 9000).unwrap(), "Shut down at 00:02");
        power.connected();
        assert_eq!((note(&power, 9000), power.is_counting()), (None, false));
    }

    #[test]
    fn a_pc_that_drops_out_by_itself_needs_a_look() {
        let mut power = PcPower::default();
        power.lost(at(10));
        assert!(power.away(at(10)).is_none() && note(&power, 10).is_none());

        // The countdown had been called off.
        let mut power = leaving(PowerAction::ShutDown, 60);
        power.heard(&PowerState::Staying, at(20));
        power.lost(at(30));
        assert_eq!(power.away(at(30)), None);
        // It went long before its time.
        let mut power = leaving(PowerAction::ShutDown, 600);
        power.lost(at(30));
        assert_eq!(power.away(at(30)), None);
        // Signing out leaves the PC on.
        let mut power = leaving(PowerAction::SignOut, 0);
        power.lost(at(1));
        assert_eq!(power.away(at(1)), None);
        // Windows refused, and then the cable came loose.
        let mut power = leaving(PowerAction::ShutDown, 0);
        let reason = "Windows said no".into();
        power.heard(&PowerState::Stuck { action: PowerAction::ShutDown, reason }, at(1));
        power.lost(at(2));
        assert_eq!(power.away(at(2)), None);
    }

    #[test]
    fn a_restart_should_not_take_forever() {
        let mut power = leaving(PowerAction::Restart, 0);
        power.lost(at(5));
        assert_eq!(note(&power, 60).unwrap(), "Restarting");
        assert_eq!(power.away(at(60)), Some(Away::Starting));
        assert_eq!(note(&power, 900).unwrap(), "Restarting since 00:00");
        assert_eq!(power.away(at(900)), None);
        let mut power = leaving(PowerAction::Sleep, 0);
        power.lost(at(5));
        assert_eq!(power.away(at(900)), Some(Away::Asleep));
        assert_eq!(note(&power, 900).unwrap(), "Asleep since 00:00");
    }

    #[test]
    fn one_sentence_covers_every_countdown() {
        let pc = |name: &str, action, seconds| (format!("{name}'s PC"), action, seconds);
        let (down, out) = (PowerAction::ShutDown, PowerAction::SignOut);
        let words = |all: &[(String, PowerAction, u32)]| in_words(all);
        assert_eq!(words(&[]), (String::new(), false));
        assert_eq!(words(&[pc("Priya", down, 45)]).0, "Priya's PC shuts down in 0:45");
        assert_eq!(words(&[pc("Priya", down, 0)]), ("Priya's PC is shutting down".into(), false));
        let class = [pc("Priya", down, 46), pc("Dev", down, 45), pc("Ella", down, 45)];
        assert_eq!(words(&class), ("3 PCs shut down in 0:45".into(), true));
        let class = [pc("Priya", down, 600), pc("Dev", down, 45)];
        assert_eq!(words(&class).0, "2 PCs shut down soon, the first in 0:45");
        let class = [pc("Priya", down, 0), pc("Dev", out, 45)];
        let mixed = "2 PCs are about to be switched off or left, the first in 0:45";
        assert_eq!(words(&class), (mixed.into(), true));
        assert_eq!(words(&[pc("A", down, 0), pc("B", down, 0)]).0, "2 PCs are shutting down");
    }
}
