//! Compares the hardware that a PC has with the hardware that belongs to it.

use rw_proto::{
    EquipmentState, LastUser, ListedPart, Loss, MOST_CHANGES, MOST_PARTS, Part, PartChange,
    PartEvent, PartKind, Standing,
};
use serde::{Deserialize, Serialize};

/// What a PC finds when it looks at itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inventory {
    pub parts: Vec<Part>,
    /// Ways of finding parts that didn't work this time. Whatever was found in such a
    /// way before counts as there. They are what a part's ID begins with.
    pub unread: Vec<&'static str>,
}

/// Windows takes a while to find everything. What turns up within this time after the
/// first look belongs to the PC as well, in milliseconds.
const SETTLING: i64 = 10 * 60 * 1000;
/// Everything has to be missing for so long, in milliseconds: Windows also lets go of a
/// device when it gets a new driver.
const GRACE: u64 = 4_000;
/// Windows finds what is plugged in one after the other when it starts.
const GRACE_AT_START: u64 = 60 * 1000;
const STARTING: u64 = 2 * 60 * 1000;
/// Many screens can't be told from missing ones while they are switched off.
const GRACE_FOR_SCREENS: u64 = 10 * 60 * 1000;

/// Something that belongs to this PC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Kept {
    part: Part,
    #[serde(default)]
    loss: Option<Loss>,
    /// It wasn't there the last time, but that needn't mean anything yet.
    #[serde(skip)]
    doubt: Option<Doubt>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Doubt {
    loss: Loss,
    /// By the clock that only runs forward.
    since: u64,
}

/// The list of a PC, as it is on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Stock {
    /// When it began.
    since: Option<i64>,
    /// When it looked last.
    looked: i64,
    last_user: Option<LastUser>,
    belongs: Vec<Kept>,
    /// What is there as well.
    extras: Vec<Part>,
    /// The oldest first.
    changes: Vec<PartChange>,
}

/// What time it is: for people, and by a clock that only runs forward.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moment {
    pub(crate) clock: i64,
    pub(crate) ms: u64,
}

fn way(id: &str) -> &str {
    id.split(':').next().unwrap_or_default()
}

/// How long something that is gone since this moment may stay away.
fn grace(kind: PartKind, since: u64) -> u64 {
    match kind {
        PartKind::Screen => GRACE_FOR_SCREENS,
        _ if since < STARTING && !kind.is_inside() => GRACE_AT_START,
        _ => GRACE,
    }
}

fn new_kept(part: Part) -> Kept {
    Kept { part, loss: None, doubt: None }
}

impl Stock {
    /// One that has been kept for a while, up to this moment.
    pub(crate) fn kept_since(since: i64, parts: Vec<Part>, last_user: LastUser) -> Self {
        Self {
            since: Some(since),
            looked: last_user.until,
            last_user: Some(last_user),
            belongs: parts.into_iter().map(new_kept).collect(),
            ..Self::default()
        }
    }

    /// Takes in what is there right now. Returns whether anybody has to hear of it.
    pub(crate) fn take_in(&mut self, found: Inventory, user: Option<&str>, now: Moment) -> bool {
        let before = self.state(None);
        let Inventory { parts: mut left, unread } = found;
        left.truncate(MOST_PARTS);
        let last_look = self.since.map(|_| self.looked);

        // Of two that are alike, the one that is still in its place comes first.
        let mut there = vec![false; self.belongs.len()];
        for by_place in [true, false] {
            for (kept, there) in self.belongs.iter_mut().zip(&mut there) {
                let is_it = |part: &Part| {
                    part.id == kept.part.id && (!by_place || part.place == kept.part.place)
                };
                if !*there && let Some(position) = left.iter().position(is_it) {
                    kept.part = left.remove(position);
                    *there = true;
                }
            }
        }
        for (kept, there) in self.belongs.iter_mut().zip(there) {
            if there {
                kept.doubt = None;
                if kept.loss.take().is_some() {
                    let part = kept.part.clone();
                    let event = PartEvent::Returned;
                    self.changes.push(PartChange { at: now.clock, part, event });
                }
            } else if kept.loss.is_none() && !unread.contains(&way(&kept.part.id)) {
                let doubt = kept.doubt.get_or_insert_with(|| Doubt {
                    loss: Loss {
                        last_seen: last_look.unwrap_or(now.clock).min(now.clock),
                        noticed: now.clock,
                        last_user: self.last_user.clone(),
                    },
                    since: now.ms,
                });
                if now.ms.saturating_sub(doubt.since) >= grace(kept.part.kind, doubt.since) {
                    let (loss, part) = (doubt.loss.clone(), kept.part.clone());
                    kept.loss = Some(loss.clone());
                    kept.doubt = None;
                    let event = PartEvent::Lost(loss);
                    self.changes.push(PartChange { at: now.clock, part, event });
                }
            }
        }

        let since = *self.since.get_or_insert(now.clock);
        let is_settling = (since..since + SETTLING).contains(&now.clock);
        let mut known = std::mem::take(&mut self.extras);
        for part in left {
            let is_known = known.iter().position(|extra| extra.id == part.id);
            if let Some(position) = is_known {
                known.remove(position);
            } else if part.kind.is_personal() {
            } else if is_settling {
                self.belongs.push(new_kept(part));
                continue;
            } else {
                let (at, event) = (now.clock, PartEvent::Appeared);
                self.changes.push(PartChange { at, part: part.clone(), event });
            }
            self.extras.push(part);
        }
        // Nobody knows whether these are still there.
        self.extras.extend(known.into_iter().filter(|extra| unread.contains(&way(&extra.id))));

        self.looked = now.clock;
        if let Some(name) = user {
            self.last_user = Some(LastUser { name: name.to_owned(), until: now.clock });
        }
        self.shorten();
        self.state(None) != before
    }

    /// Whether something isn't there although it should be, and it's worth looking again
    /// soon.
    pub(crate) fn is_in_doubt(&self) -> bool {
        let in_doubt = self.belongs.iter().filter(|kept| kept.doubt.is_some());
        in_doubt.into_iter().any(|kept| kept.part.kind != PartKind::Screen)
    }

    /// From now on these belong to the PC.
    pub(crate) fn add(&mut self, wanted: &[Part], by: &str, now: Moment) {
        for id in ids(wanted) {
            let is_it = |part: &Part| part.id == id;
            for part in take_out(&mut self.extras, is_it) {
                self.belong(part, by, now);
            }
        }
        self.shorten();
    }

    /// These don't belong to the PC any more.
    pub(crate) fn remove(&mut self, wanted: &[Part], by: &str, now: Moment) {
        for id in ids(wanted) {
            let is_missing = |kept: &Kept| kept.part.id == id && kept.loss.is_some();
            let has_missing = self.belongs.iter().any(is_missing);
            let gone = take_out(&mut self.belongs, |kept| {
                kept.part.id == id && (kept.loss.is_some() || !has_missing)
            });
            for kept in gone {
                self.let_go(kept, by, now);
            }
        }
        self.shorten();
    }

    /// Whatever is there belongs to the PC, and nothing else.
    pub(crate) fn as_it_is(&mut self, by: &str, now: Moment) {
        for kept in take_out(&mut self.belongs, |kept| kept.loss.is_some()) {
            self.let_go(kept, by, now);
        }
        for part in take_out(&mut self.extras, |part| !part.kind.is_personal()) {
            self.belong(part, by, now);
        }
        self.shorten();
    }

    fn belong(&mut self, part: Part, by: &str, now: Moment) {
        let event = PartEvent::Added { by: by.to_owned() };
        self.changes.push(PartChange { at: now.clock, part: part.clone(), event });
        self.belongs.push(new_kept(part));
    }

    fn let_go(&mut self, kept: Kept, by: &str, now: Moment) {
        let event = PartEvent::Removed { by: by.to_owned() };
        self.changes.push(PartChange { at: now.clock, part: kept.part.clone(), event });
        if kept.loss.is_none() && kept.doubt.is_none() {
            self.extras.push(kept.part);
        }
    }

    fn shorten(&mut self) {
        let too_many = self.changes.len().saturating_sub(MOST_CHANGES);
        self.changes.drain(..too_many);
    }

    /// What every console is told.
    pub(crate) fn state(&self, problem: Option<String>) -> EquipmentState {
        let belongs = self.belongs.iter().map(|kept| ListedPart {
            part: kept.part.clone(),
            standing: kept.loss.clone().map_or(Standing::Here, Standing::Missing),
        });
        let extras = self.extras.iter().cloned();
        let extras = extras.map(|part| ListedPart { part, standing: Standing::Extra });
        let mut parts: Vec<_> = belongs.chain(extras).collect();
        // The same ones always come in the same order, whichever way they were found.
        parts.sort_by(|a, b| {
            let order = |listed: &ListedPart| {
                (listed.part.kind, listed.part.place.clone(), listed.part.id.clone())
            };
            order(a).cmp(&order(b))
        });
        EquipmentState { since: self.since, parts, changes: self.changes.clone(), problem }
    }
}

fn ids(parts: &[Part]) -> Vec<&str> {
    let mut ids: Vec<_> = parts.iter().map(|part| part.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn take_out<T>(from: &mut Vec<T>, mut is_it: impl FnMut(&T) -> bool) -> Vec<T> {
    from.extract_if(.., |item| is_it(item)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60 * 1000;
    const GB: u64 = 1 << 30;

    fn at(minutes: i64) -> Moment {
        Moment { clock: minutes * MINUTE, ms: (minutes * MINUTE) as u64 }
    }

    fn module(serial: &str, place: &str) -> Part {
        Part {
            kind: PartKind::Memory,
            id: format!("board:KF432:{serial}"),
            name: "Kingston KF432C16BB/8".into(),
            serial: (!serial.is_empty()).then(|| serial.to_owned()),
            place: Some(place.into()),
            size: Some(8 * GB),
        }
    }

    fn device(kind: PartKind, name: &str) -> Part {
        Part {
            kind,
            id: format!("usb:{name}"),
            name: name.into(),
            serial: None,
            place: None,
            size: None,
        }
    }

    fn mouse() -> Part {
        device(PartKind::Mouse, "Logitech M90")
    }

    fn found(parts: &[Part]) -> Inventory {
        Inventory { parts: parts.to_vec(), unread: Vec::new() }
    }

    /// One that has settled, and looked last after an hour.
    fn stock(parts: &[Part]) -> Stock {
        let mut stock = Stock::default();
        assert!(stock.take_in(found(parts), Some("amira"), at(0)));
        assert!(!stock.take_in(found(parts), Some("amira"), at(60)));
        stock
    }

    fn missing(stock: &Stock) -> Vec<(String, Loss)> {
        let place = |part: &Part| part.place.clone().unwrap_or_else(|| part.name.clone());
        stock.state(None).missing().map(|(part, loss)| (place(part), loss.clone())).collect()
    }

    fn events(stock: &Stock) -> Vec<&PartEvent> {
        stock.changes.iter().map(|change| &change.event).collect()
    }

    #[test]
    fn memory_that_was_taken_out_overnight_is_missed_in_the_morning() {
        let both = [module("111", "DIMM A1"), module("222", "DIMM B1")];
        let mut stock = stock(&both);
        // The PC starts again. The clock that only runs forward begins anew.
        let text = toml::to_string(&stock).unwrap();
        stock = toml::from_str(&text).unwrap();
        let morning = |ms| Moment { clock: 1000 * MINUTE + ms as i64, ms };
        // What is left sits in another place now.
        let left = found(&[module("222", "DIMM A1")]);
        assert!(stock.take_in(left.clone(), None, morning(0)) && stock.is_in_doubt());
        assert_eq!(missing(&stock), []);
        assert!(stock.take_in(left.clone(), None, morning(5_000)));
        let last_user = Some(LastUser { name: "amira".into(), until: 60 * MINUTE });
        let loss = Loss { last_seen: 60 * MINUTE, noticed: 1000 * MINUTE, last_user };
        assert_eq!(missing(&stock), [("DIMM A1".to_owned(), loss)]);
        // That is said once, and it stays missing.
        assert!(!stock.take_in(left, Some("ben"), morning(60_000)) && !stock.is_in_doubt());
        assert_eq!(events(&stock).len(), 1);
        // Somebody puts it back.
        assert!(stock.take_in(found(&both), Some("ben"), morning(120_000)));
        assert_eq!(missing(&stock), []);
        assert_eq!(events(&stock)[1], &PartEvent::Returned);
    }

    #[test]
    fn a_device_that_is_gone_for_a_moment_is_not_missing() {
        let mut stock = stock(&[mouse()]);
        assert!(!stock.take_in(found(&[]), Some("amira"), at(61)));
        assert!(stock.is_in_doubt());
        assert!(!stock.take_in(found(&[mouse()]), Some("amira"), at(62)));
        assert!(!stock.is_in_doubt() && events(&stock).is_empty());
    }

    #[test]
    fn a_pc_that_has_just_started_waits_for_what_is_plugged_in() {
        let mut stock = stock(&[mouse()]);
        let start = |seconds: i64| Moment {
            clock: 1000 * MINUTE + seconds * 1000,
            ms: seconds as u64 * 1000,
        };
        for seconds in [5, 10, 30, 60] {
            assert!(!stock.take_in(found(&[]), None, start(seconds)), "after {seconds} s");
        }
        assert!(stock.take_in(found(&[]), None, start(65)));
        assert_eq!(missing(&stock)[0].1.noticed, 1000 * MINUTE + 5_000);
    }

    #[test]
    fn a_screen_may_be_switched_off_for_a_while() {
        let mut stock = stock(&[device(PartKind::Screen, "Dell P2419H")]);
        for minute in 61..71 {
            assert!(!stock.take_in(found(&[]), None, at(minute)), "after minute {minute}");
        }
        assert!(!stock.is_in_doubt());
        assert!(stock.take_in(found(&[]), None, at(71)));
        assert_eq!(missing(&stock)[0].1.last_seen, 60 * MINUTE);
    }

    #[test]
    fn of_two_alike_the_one_in_the_empty_place_is_missing() {
        let mut stock = stock(&[module("", "DIMM A1"), module("", "DIMM B1")]);
        for minute in [61, 62] {
            stock.take_in(found(&[module("", "DIMM B1")]), None, at(minute));
        }
        assert_eq!(missing(&stock).len(), 1);
        assert_eq!(missing(&stock)[0].0, "DIMM A1");
    }

    #[test]
    fn nothing_is_missing_because_the_pc_could_not_look() {
        let mut stock = stock(&[mouse(), module("111", "DIMM A1")]);
        let blind = Inventory { parts: vec![module("111", "DIMM A1")], unread: vec!["usb"] };
        for minute in [61, 62] {
            assert!(!stock.take_in(blind.clone(), None, at(minute)));
        }
        assert_eq!(missing(&stock), []);
    }

    #[test]
    fn new_things_are_listed_but_belong_to_nobody_yet() {
        let stick = device(PartKind::Stick, "SanDisk Ultra");
        let camera = device(PartKind::Camera, "Logitech C270");
        let mut stock = stock(&[mouse()]);
        let all = [mouse(), stick.clone(), camera.clone()];
        assert!(stock.take_in(found(&all), None, at(61)));
        // Whose stick it is, is nobody's business.
        assert_eq!(stock.changes.len(), 1);
        assert_eq!(
            (&stock.changes[0].part, &stock.changes[0].event),
            (&camera, &PartEvent::Appeared)
        );
        // They may go again.
        assert!(stock.take_in(found(&[mouse()]), None, at(62)));
        assert!(!stock.is_in_doubt() && stock.extras.is_empty());
        // Unless somebody says that they belong here.
        stock.take_in(found(&all), None, at(63));
        stock.add(std::slice::from_ref(&camera), "Ms Okonkwo", at(64));
        assert_eq!(events(&stock).last(), Some(&&PartEvent::Added { by: "Ms Okonkwo".into() }));
        for minute in [65, 66] {
            stock.take_in(found(&[mouse()]), None, at(minute));
        }
        assert_eq!(missing(&stock)[0].0, "Logitech C270");
    }

    #[test]
    fn what_windows_finds_late_belongs_to_the_pc_as_well() {
        let mut stock = Stock::default();
        stock.take_in(found(&[]), None, at(0));
        stock.take_in(found(&[mouse(), device(PartKind::Phone, "Phone")]), None, at(2));
        let standings: Vec<_> =
            stock.state(None).parts.into_iter().map(|listed| listed.standing).collect();
        assert_eq!(standings, [Standing::Here, Standing::Extra]);
        assert!(stock.changes.is_empty());
    }

    #[test]
    fn a_teacher_says_what_belongs_to_the_pc() {
        let old = module("111", "DIMM A1");
        let mut stock = stock(&[old.clone(), mouse()]);
        let now = [module("333", "DIMM A1"), mouse(), device(PartKind::Stick, "SanDisk Ultra")];
        for minute in [61, 62] {
            stock.take_in(found(&now), None, at(minute));
        }
        assert_eq!(missing(&stock).len(), 1);
        stock.as_it_is("Ms Okonkwo", at(63));
        assert_eq!(missing(&stock), []);
        let belongs: Vec<_> = stock.belongs.iter().map(|kept| kept.part.clone()).collect();
        assert_eq!(belongs, [mouse(), module("333", "DIMM A1")]);
        assert_eq!(stock.extras.len(), 1);
        // One that is there can be taken off the list too, and nobody misses it later.
        stock.remove(&[mouse()], "Ms Okonkwo", at(64));
        assert_eq!(stock.extras.len(), 2);
        for minute in [65, 66] {
            stock.take_in(found(&now[..1]), None, at(minute));
        }
        assert_eq!(missing(&stock), []);
    }

    #[test]
    fn only_so_many_changes_are_kept() {
        let mut stock = stock(&[]);
        for round in 0..MOST_CHANGES as i64 {
            stock.take_in(found(&[mouse()]), None, at(100 + 2 * round));
            stock.take_in(found(&[]), None, at(101 + 2 * round));
            stock.take_in(found(&[device(PartKind::Camera, "C270")]), None, at(101 + 2 * round));
        }
        assert_eq!(stock.changes.len(), MOST_CHANGES);
    }
}
