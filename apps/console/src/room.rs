//! What the board shows and how it reacts, worked out without any window.
//!
//! The windows only draw what this says, so selection, filtering, keyboard
//! movement and layout can all be tested directly.

use std::{
    cmp::Ordering,
    collections::{BTreeSet, HashMap, HashSet},
};

use jiff::{Timestamp, tz::TimeZone};
use rw_console::{
    ConsoleEvent, ConsoleSettings, KnownEquipment, KnownPc, LinkState, Place, RulesOrder,
    RulesSettings,
};
use rw_proto::{PowerAction, PublicKey, ScreenState, StudentStatus, TeacherHere};
use slint::{Image, ModelRc, VecModel};

use crate::{
    equipment_words,
    leaving::{self, Away, PcPower},
    rules_words::{DeskRules, Standing, Waiting},
    ui::{
        CameraLook, DeskState, DeskView, Direction, FactView, NeedKind, NeedView, SelectionView,
        TapeState, VoiceState,
    },
};

/// Someone who hasn't touched their PC for this long is worth a mention.
const IDLE_AFTER: u32 = 300;
/// New PCs line up in rows of this many until the teacher arranges them.
const DESKS_PER_ROW: usize = 6;
const GAP: f32 = 14.0;
const SMALLEST_TILE: f32 = 92.0;
const LARGEST_TILE: f32 = 480.0;
/// Below this width a tile shows no picture.
const PICTURE_FROM: f32 = 124.0;

/// The board's measurements, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Metrics {
    pub grid: bool,
    pub columns: usize,
    pub tile: f32,
    pub step_x: f32,
    pub step_y: f32,
    pub margin: f32,
    pub head: f32,
    pub width: f32,
    pub height: f32,
    pub scroll_x: f32,
    pub scroll_y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Area {
    fn overlaps(&self, other: &Area) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }
}

impl Metrics {
    /// Where a desk is drawn.
    fn area(&self, index: usize, place: Place) -> Area {
        let (column, row) = if self.grid {
            let columns = self.columns.max(1);
            ((index % columns) as f32, (index / columns) as f32)
        } else {
            (place.x, place.y)
        };
        let left = self.margin + column * self.step_x;
        let top = self.margin + self.head + row * self.step_y;
        Area { left, top, right: left + self.step_x - GAP, bottom: top + self.step_y - GAP }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// Show this group and the groups inside it.
    pub group: Option<Vec<String>>,
    pub search: String,
    pub only_connected: bool,
}

impl Filter {
    fn is_in_group(&self, desk: &Desk) -> bool {
        self.group.as_ref().is_none_or(|group| desk.pc.group.starts_with(group))
    }
}

#[derive(Clone, Debug)]
struct Desk {
    id: i32,
    pc: KnownPc,
    place: Place,
    link: LinkState,
    /// When it last went offline during this session.
    lost: Option<Timestamp>,
    status: Option<StudentStatus>,
    hand: Option<Timestamp>,
    has_picture: bool,
    power: PcPower,
    rules: DeskRules,
    /// How far files are on their way to or from it, if any are.
    moving: Option<f32>,
    tape: TapeState,
    voice: VoiceState,
    camera: CameraLook,
    /// What has gone missing from it.
    gone: Gone,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Gone {
    /// For the desk, such as "Memory missing".
    badge: String,
    small_badge: String,
    /// Such as "8 GB of memory". Empty if everything is there.
    parts: String,
}

impl Desk {
    fn is_connected(&self) -> bool {
        self.link == LinkState::Online
    }

    fn state(&self, now: Timestamp, paused: bool) -> DeskState {
        match self.link {
            LinkState::Offline => match self.power.away(now) {
                Some(Away::Off) => DeskState::Off,
                Some(Away::Asleep) => DeskState::Asleep,
                Some(Away::Starting) => DeskState::Starting,
                None => DeskState::Offline,
            },
            LinkState::Incompatible => DeskState::Outdated,
            LinkState::Online => match self.status.as_ref().map(|status| status.screen) {
                Some(ScreenState::Protected) => DeskState::Protected,
                Some(ScreenState::NoUser) => DeskState::Nobody,
                Some(ScreenState::Unavailable) => DeskState::Unavailable,
                _ if paused => DeskState::Paused,
                _ if self.has_picture => DeskState::Live,
                _ => DeskState::Waiting,
            },
        }
    }

    /// Whether a packet to its network card might switch it on.
    fn can_be_woken(&self) -> bool {
        self.link == LinkState::Offline && !self.pc.cards.is_empty()
    }

    fn standing(&self, now: Timestamp) -> Option<Standing> {
        self.rules.standing(self.link == LinkState::Online, now)
    }

    fn note(&self, now: Timestamp, zone: &TimeZone) -> String {
        if let Some(note) = self.power.note(now, zone) {
            return note;
        }
        if self.link == LinkState::Online
            && let Some(note) = self.rules.note(now)
        {
            return note;
        }
        match (self.link, &self.status) {
            (LinkState::Offline, _) => match self.lost {
                Some(at) => format!("Off since {}", clock(at, zone)),
                None => String::new(),
            },
            (LinkState::Online, Some(status)) if status.screen == ScreenState::Live => {
                if status.idle_seconds >= IDLE_AFTER {
                    format!("Idle for {}", minutes(i64::from(status.idle_seconds)))
                } else {
                    status.active_app.clone().unwrap_or_default()
                }
            }
            _ => String::new(),
        }
    }
}

/// Every desk, who is chosen, and which ones are shown.
#[derive(Default)]
pub struct Room {
    desks: Vec<Desk>,
    ids: HashMap<PublicKey, i32>,
    shown: Vec<usize>,
    chosen: HashSet<PublicKey>,
    /// Where the keyboard is.
    current: Option<PublicKey>,
    /// Where a range started.
    anchor: Option<PublicKey>,
    filter: Filter,
    grid: bool,
    paused: bool,
    /// Whose console this is.
    teacher: String,
}

impl Room {
    /// Takes over the list of PCs from the settings.
    pub fn sync(&mut self, settings: &ConsoleSettings) {
        let mut old: HashMap<PublicKey, Desk> =
            self.desks.drain(..).map(|desk| (desk.pc.key, desk)).collect();
        let mut free = FreePlaces::new(settings.pcs.iter().filter_map(|pc| pc.place));
        for pc in &settings.pcs {
            let place = pc.place.unwrap_or_else(|| free.next());
            let next_id = self.ids.len() as i32;
            let id = *self.ids.entry(pc.key).or_insert(next_id);
            let desk = match old.remove(&pc.key) {
                Some(desk) => Desk { pc: pc.clone(), place, ..desk },
                None => Desk {
                    id,
                    pc: pc.clone(),
                    place,
                    link: LinkState::Offline,
                    lost: None,
                    status: None,
                    hand: None,
                    has_picture: false,
                    power: PcPower::default(),
                    rules: DeskRules::default(),
                    moving: None,
                    tape: TapeState::None,
                    voice: VoiceState::None,
                    camera: CameraLook::None,
                    gone: Gone::default(),
                },
            };
            self.desks.push(desk);
        }
        self.teacher.clone_from(&settings.display_name);
        self.set_orders(&settings.rules);
        self.refilter();
    }

    /// Takes over what PCs that are away hear about rules when they're back.
    pub fn set_orders(&mut self, rules: &RulesSettings) {
        for desk in &mut self.desks {
            let waiting = rules.waiting_for(&desk.pc.key).and_then(|order| match order {
                RulesOrder::TakeAway => Some(Waiting::End),
                RulesOrder::Use { set, until } => {
                    let name = rules.set(*set)?.name.clone();
                    Some(Waiting::Use { name, until: *until })
                }
            });
            desk.rules.set_waiting(waiting);
        }
    }

    /// Takes in how far files are on their way. Returns whether the board changed.
    pub fn set_moving(&mut self, moving: HashMap<PublicKey, f32>) -> bool {
        let mut has_changed = false;
        for desk in &mut self.desks {
            let now = moving.get(&desk.pc.key).copied();
            has_changed |= desk.moving != now;
            desk.moving = now;
        }
        has_changed
    }

    /// Takes in whose screens are recorded. The others aren't.
    pub fn set_tapes(&mut self, tapes: HashMap<PublicKey, TapeState>) {
        for desk in &mut self.desks {
            desk.tape = tapes.get(&desk.pc.key).copied().unwrap_or(TapeState::None);
        }
    }

    /// Who is being called, and who can't hear the teacher.
    pub fn set_voices(&mut self, voices: HashMap<PublicKey, VoiceState>) {
        for desk in &mut self.desks {
            desk.voice = voices.get(&desk.pc.key).copied().unwrap_or(VoiceState::None);
        }
    }

    /// Whose cameras are on, and who has been asked.
    pub fn set_cameras(&mut self, cameras: &HashMap<PublicKey, CameraLook>) {
        for desk in &mut self.desks {
            desk.camera = cameras.get(&desk.pc.key).copied().unwrap_or(CameraLook::None);
        }
    }

    pub fn tape(&self, key: &PublicKey) -> TapeState {
        let desk = self.desks.iter().find(|desk| desk.pc.key == *key);
        desk.map_or(TapeState::None, |desk| desk.tape)
    }

    /// Takes in something that happened. Returns whether the board changed.
    pub fn apply(&mut self, event: &ConsoleEvent, now: Timestamp) -> bool {
        let (ConsoleEvent::Link { pc, .. }
        | ConsoleEvent::Status { pc, .. }
        | ConsoleEvent::Hand { pc, .. }
        | ConsoleEvent::Rules { pc, .. }
        | ConsoleEvent::Blocked { pc, .. }
        | ConsoleEvent::Power { pc, .. }) = event
        else {
            return false;
        };
        let Some(desk) = self.desks.iter_mut().find(|desk| desk.pc.key == *pc) else {
            return false;
        };
        match event {
            ConsoleEvent::Link { state, .. } => {
                if desk.link == LinkState::Online && *state == LinkState::Offline {
                    desk.lost = Some(now);
                    desk.power.lost(now);
                }
                if *state == LinkState::Online {
                    desk.power.connected();
                }
                if *state != LinkState::Online {
                    desk.status = None;
                    desk.hand = None;
                    desk.has_picture = false;
                    desk.rules.went_away();
                }
                desk.link = *state;
            }
            ConsoleEvent::Status { status, .. } => desk.status = Some(status.clone()),
            ConsoleEvent::Power { state, .. } => desk.power.heard(state, now),
            ConsoleEvent::Rules { state, .. } => desk.rules.heard(state.clone()),
            ConsoleEvent::Blocked { what, .. } => desk.rules.blocked(what.clone(), now),
            ConsoleEvent::Hand { raised, .. } => {
                desk.hand = if *raised { desk.hand.or(Some(now)) } else { None };
            }
            ConsoleEvent::PcChanged(_)
            | ConsoleEvent::Closed { .. }
            | ConsoleEvent::Answered { .. }
            | ConsoleEvent::Failed { .. }
            | ConsoleEvent::ShareChanged
            | ConsoleEvent::TransferChanged
            | ConsoleEvent::VoiceChanged
            | ConsoleEvent::CallEnded { .. }
            | ConsoleEvent::CamerasChanged
            | ConsoleEvent::CameraEnded { .. }
            | ConsoleEvent::RecordingChanged
            | ConsoleEvent::SendingChanged
            | ConsoleEvent::FeedChanged
            | ConsoleEvent::HistoryChanged
            | ConsoleEvent::UsageChanged
            | ConsoleEvent::SharedInput { .. }
            | ConsoleEvent::Refused { .. }
            | ConsoleEvent::NotListening { .. }
            | ConsoleEvent::Equipment { .. }
            | ConsoleEvent::Terminal { .. } => return false,
        }
        if self.filter.only_connected {
            self.refilter();
        }
        true
    }

    /// Whether any PC has something missing.
    pub fn misses_something(&self) -> bool {
        self.desks.iter().any(|desk| !desk.gone.parts.is_empty())
    }

    /// Takes in what a PC has told about its hardware.
    pub fn set_gone(&mut self, pc: &PublicKey, known: &KnownEquipment) -> bool {
        let Some(desk) = self.desks.iter_mut().find(|desk| desk.pc.key == *pc) else {
            return false;
        };
        let gone = Gone {
            badge: equipment_words::badge(known),
            small_badge: equipment_words::small_badge(known),
            parts: equipment_words::missing(known),
        };
        let is_news = desk.gone != gone;
        desk.gone = gone;
        is_news
    }

    /// Returns whether that is news.
    pub fn set_has_picture(&mut self, key: &PublicKey, has_picture: bool) -> bool {
        let desk = self.desks.iter_mut().find(|desk| desk.pc.key == *key);
        desk.is_some_and(|desk| {
            std::mem::replace(&mut desk.has_picture, has_picture) != has_picture
        })
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn set_grid(&mut self, grid: bool) {
        if self.grid != grid {
            self.grid = grid;
            self.refilter();
        }
    }

    pub fn set_filter(&mut self, filter: Filter) {
        self.filter = filter;
        self.refilter();
    }

    fn refilter(&mut self) {
        let search = self.filter.search.trim().to_lowercase();
        let shows = |desk: &Desk| {
            let user = desk.status.as_ref().and_then(|status| status.user.as_deref());
            (!self.filter.only_connected || desk.link == LinkState::Online)
                && self.filter.is_in_group(desk)
                && (search.is_empty()
                    || [desk.pc.label(), &desk.pc.name, user.unwrap_or_default()]
                        .iter()
                        .any(|text| text.to_lowercase().contains(&search)))
        };
        let mut shown: Vec<usize> =
            (0..self.desks.len()).filter(|&index| shows(&self.desks[index])).collect();
        shown.sort_by(|&a, &b| {
            let (a, b) = (&self.desks[a], &self.desks[b]);
            let by_name = || natural(a.pc.label(), b.pc.label());
            if self.grid {
                by_name()
            } else {
                a.place
                    .y
                    .total_cmp(&b.place.y)
                    .then(a.place.x.total_cmp(&b.place.x))
                    .then_with(by_name)
            }
        });
        self.shown = shown;
        // Never act on someone who can't be seen.
        let visible: HashSet<PublicKey> = self.shown().map(|desk| desk.pc.key).collect();
        self.chosen.retain(|key| visible.contains(key));
        self.current = self.current.filter(|key| visible.contains(key));
        self.anchor = self.anchor.filter(|key| visible.contains(key));
    }

    fn shown(&self) -> impl Iterator<Item = &Desk> {
        self.shown.iter().map(|&index| &self.desks[index])
    }

    fn position(&self, key: &PublicKey) -> Option<usize> {
        self.shown().position(|desk| desk.pc.key == *key)
    }

    pub fn key_of(&self, id: i32) -> Option<PublicKey> {
        self.desks.iter().find(|desk| desk.id == id).map(|desk| desk.pc.key)
    }

    /// The chosen PCs, in the order they are shown.
    pub fn chosen(&self) -> Vec<PublicKey> {
        self.shown().map(|desk| desk.pc.key).filter(|key| self.chosen.contains(key)).collect()
    }

    pub fn chosen_online(&self) -> Vec<PublicKey> {
        self.shown()
            .filter(|desk| desk.link == LinkState::Online && self.chosen.contains(&desk.pc.key))
            .map(|desk| desk.pc.key)
            .collect()
    }

    /// Whoever an action reaches: the chosen students who are connected, or all
    /// who are shown while nobody is chosen.
    pub fn audience(&self) -> Vec<PublicKey> {
        if self.chosen.is_empty() { self.online() } else { self.chosen_online() }
    }

    /// Whoever should see the teacher's screen: those who are chosen, or all who are
    /// shown while nobody is. PCs that are away get it when they come.
    pub fn viewers(&self) -> Vec<PublicKey> {
        let is_meant = |key: &PublicKey| self.chosen.is_empty() || self.chosen.contains(key);
        self.shown().map(|desk| desk.pc.key).filter(is_meant).collect()
    }

    /// Every PC on the board, also those that are away.
    pub fn everyone_shown(&self) -> Vec<PublicKey> {
        self.shown().map(|desk| desk.pc.key).collect()
    }

    /// The rules of each of these PCs, as they are or will be when it's back.
    pub fn rules_of(&self, pcs: &[PublicKey], now: Timestamp) -> Vec<Option<Standing>> {
        let desk = |pc: &PublicKey| self.desks.iter().find(|desk| desk.pc.key == *pc);
        pcs.iter().map(|pc| desk(pc)?.standing(now)).collect()
    }

    /// How many minutes whoever is signed in there has left today. `None` if that isn't
    /// limited, or if nobody knows.
    pub fn minutes_left(&self, pc: &PublicKey) -> Option<u32> {
        let desk = self.desks.iter().find(|desk| desk.pc.key == *pc)?;
        desk.rules.minutes_left().filter(|_| desk.link == LinkState::Online)
    }

    /// Who can be woken: those who are chosen and off, or all who are shown and off
    /// while nobody is chosen.
    pub fn sleepers(&self) -> Vec<PublicKey> {
        let is_meant = |key: &PublicKey| self.chosen.is_empty() || self.chosen.contains(key);
        let off = self.shown().filter(|desk| desk.can_be_woken()).map(|desk| desk.pc.key);
        off.filter(is_meant).collect()
    }

    /// Notes that a PC was called. It takes a while until it is back.
    pub fn woken(&mut self, key: &PublicKey, now: Timestamp) {
        if let Some(desk) = self.desks.iter_mut().find(|desk| desk.pc.key == *key) {
            desk.power.woken(now);
        }
    }

    /// Every PC with a countdown, what it leads to and how many seconds are left.
    pub fn leaving(&self, now: Timestamp) -> Vec<(PublicKey, PowerAction, u32)> {
        let countdown = |desk: &Desk| {
            let (action, seconds) = desk.power.countdown(now)?;
            Some((desk.pc.key, action, seconds))
        };
        self.desks.iter().filter_map(countdown).collect()
    }

    /// Whether anything here changes with every second.
    pub fn is_counting(&self, now: Timestamp) -> bool {
        self.desks.iter().any(|desk| desk.power.is_counting() || desk.rules.is_fresh(now))
    }

    /// Everyone else in the group on show. A student's screen is for the whole
    /// class, so a search that found this student doesn't count.
    pub fn others(&self, than: &PublicKey) -> Vec<PublicKey> {
        let group = self.desks.iter().filter(|desk| self.filter.is_in_group(desk));
        group.map(|desk| desk.pc.key).filter(|key| key != than).collect()
    }

    /// What colleagues keep in place on these PCs, as a sentence such as "LAB-03 is still
    /// locked by Mr Lind". Only they can end it.
    pub fn held_by_colleagues(
        &self,
        pcs: &[PublicKey],
        holds: impl Fn(&TeacherHere) -> bool,
        how: &str,
    ) -> Option<String> {
        let mut who = BTreeSet::new();
        let mut held = Vec::new();
        for desk in self.desks.iter().filter(|desk| pcs.contains(&desk.pc.key)) {
            let teachers = desk.status.iter().flat_map(|status| &status.teachers);
            let mut names = teachers.filter(|it| holds(it)).map(|it| it.name.as_str()).peekable();
            if names.peek().is_some() {
                held.push(desk.pc.label());
                who.extend(names);
            }
        }
        let who = names_in_words(who);
        match held.as_slice() {
            [] => None,
            [one] => Some(format!("{one} is still {how} by {who}")),
            many => Some(format!("{} PCs are still {how} by {who}", many.len())),
        }
    }

    /// Every PC, also those that a filter hides.
    pub fn everyone(&self) -> impl Iterator<Item = PublicKey> {
        self.desks.iter().map(|desk| desk.pc.key)
    }

    pub fn has_hand_up(&self, key: &PublicKey) -> bool {
        self.desks.iter().any(|desk| desk.pc.key == *key && desk.hand.is_some())
    }

    /// Everyone who is shown and connected, in order.
    pub fn online(&self) -> Vec<PublicKey> {
        self.shown().filter(|d| d.link == LinkState::Online).map(|d| d.pc.key).collect()
    }

    pub fn is_online(&self, key: &PublicKey) -> bool {
        self.desks.iter().any(|desk| desk.pc.key == *key && desk.link == LinkState::Online)
    }

    pub fn label(&self, key: &PublicKey) -> String {
        let desk = self.desks.iter().find(|desk| desk.pc.key == *key);
        desk.map(|desk| desk.pc.label().to_owned()).unwrap_or_default()
    }

    /// The PC itself, such as "Priya's PC", or "LAB-07" if it has no student's name.
    pub fn name_of_pc(&self, key: &PublicKey) -> String {
        let pc = self.desks.iter().map(|desk| &desk.pc).find(|pc| pc.key == *key);
        pc.map_or_else(String::new, |pc| match pc.label() {
            label if label == pc.name => label.to_owned(),
            label => format!("{label}'s PC"),
        })
    }

    pub fn status(&self, key: &PublicKey) -> Option<&StudentStatus> {
        self.desks.iter().find(|desk| desk.pc.key == *key)?.status.as_ref()
    }

    pub fn state(&self, key: &PublicKey, now: Timestamp) -> DeskState {
        let desk = self.desks.iter().find(|desk| desk.pc.key == *key);
        desk.map_or(DeskState::Offline, |desk| desk.state(now, false))
    }

    pub fn choose_all(&mut self) {
        self.chosen = self.shown().map(|desk| desk.pc.key).collect();
    }

    pub fn choose_none(&mut self) {
        self.chosen.clear();
        self.anchor = None;
    }

    pub fn choose_only(&mut self, key: PublicKey) {
        self.chosen = HashSet::from([key]);
        self.current = Some(key);
        self.anchor = Some(key);
    }

    /// Someone pressed a desk. `keep` leaves an existing group choice alone, so
    /// that all of it can be dragged.
    pub fn press(&mut self, key: PublicKey, control: bool, shift: bool, keep: bool, at: &Metrics) {
        if shift {
            self.extend_to(key, at);
        } else if control {
            self.toggle(key);
        } else if !(keep && self.chosen.contains(&key)) {
            self.choose_only(key);
        }
        self.current = Some(key);
    }

    fn toggle(&mut self, key: PublicKey) {
        if !self.chosen.remove(&key) {
            self.chosen.insert(key);
        }
        self.current = Some(key);
        self.anchor = Some(key);
    }

    pub fn toggle_current(&mut self) {
        if let Some(key) = self.current {
            self.toggle(key);
        }
    }

    /// Before a menu opens: a desk outside the choice becomes the choice.
    pub fn choose_for_menu(&mut self, key: PublicKey) {
        if !self.chosen.contains(&key) {
            self.choose_only(key);
        }
        self.current = Some(key);
    }

    pub fn current(&self) -> Option<PublicKey> {
        self.current
    }

    /// Chooses everything between where the range started and `key`: a run of
    /// desks in the grid, a box around both on the plan.
    fn extend_to(&mut self, key: PublicKey, at: &Metrics) {
        let anchor = *self.anchor.get_or_insert(key);
        let (Some(from), Some(to)) = (self.position(&anchor), self.position(&key)) else {
            return;
        };
        if self.grid {
            let run = from.min(to)..=from.max(to);
            self.chosen = run.map(|index| self.desks[self.shown[index]].pc.key).collect();
        } else {
            let area = |index: usize| at.area(index, self.desks[self.shown[index]].place);
            let (a, b) = (area(from), area(to));
            let around = Area {
                left: a.left.min(b.left),
                top: a.top.min(b.top),
                right: a.right.max(b.right),
                bottom: a.bottom.max(b.bottom),
            };
            self.chosen = self.inside(&around, at).collect();
        }
        self.current = Some(key);
    }

    fn inside<'a>(
        &'a self,
        area: &'a Area,
        at: &'a Metrics,
    ) -> impl Iterator<Item = PublicKey> + 'a {
        self.shown()
            .enumerate()
            .filter(|(index, desk)| at.area(*index, desk.place).overlaps(area))
            .map(|(_, desk)| desk.pc.key)
    }

    pub fn choose_inside(&mut self, area: Area, add: bool, at: &Metrics) {
        let found: Vec<PublicKey> = self.inside(&area, at).collect();
        if !add {
            self.chosen.clear();
        }
        self.chosen.extend(found);
    }

    /// The desks on screen right now. Only these need pictures.
    pub fn in_view(&self, at: &Metrics) -> Vec<PublicKey> {
        let view = Area {
            left: at.scroll_x,
            top: at.scroll_y,
            right: at.scroll_x + at.width,
            bottom: at.scroll_y + at.height,
        };
        self.inside(&view, at).collect()
    }

    /// Moves the keyboard position. Returns where to scroll to.
    pub fn step(&mut self, direction: Direction, extend: bool, at: &Metrics) -> Option<Area> {
        let count = self.shown.len();
        if count == 0 {
            return None;
        }
        let next = match self.current.and_then(|key| self.position(&key)) {
            None => 0,
            Some(from) => match direction {
                Direction::First => 0,
                Direction::Last => count - 1,
                _ if self.grid => {
                    let columns = at.columns.max(1);
                    let to = match direction {
                        Direction::Left => from.checked_sub(1),
                        Direction::Right => Some(from + 1),
                        Direction::Up => from.checked_sub(columns),
                        _ => Some(from + columns),
                    };
                    to.filter(|&to| to < count).unwrap_or(from)
                }
                _ => self.nearest(from, direction).unwrap_or(from),
            },
        };
        let key = self.desks[self.shown[next]].pc.key;
        if extend {
            self.anchor = self.anchor.or(self.current);
            self.extend_to(key, at);
        } else {
            self.choose_only(key);
        }
        Some(at.area(next, self.desks[self.shown[next]].place))
    }

    /// The closest desk in a direction. Being off to the side counts double, so
    /// moving right prefers the same row.
    fn nearest(&self, from: usize, direction: Direction) -> Option<usize> {
        let start = self.desks[self.shown[from]].place;
        let cost = |place: Place| {
            let (dx, dy) = (place.x - start.x, place.y - start.y);
            let (ahead, aside) = match direction {
                Direction::Left => (-dx, dy),
                Direction::Right => (dx, dy),
                Direction::Up => (-dy, dx),
                _ => (dy, dx),
            };
            (ahead > 0.1).then_some(ahead + 2.0 * aside.abs())
        };
        self.shown()
            .enumerate()
            .filter_map(|(index, desk)| Some((index, cost(desk.place)?)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }

    /// Moves the chosen desks and returns every place to save. All desks get
    /// one, so nobody jumps when a new PC joins.
    pub fn move_chosen(&mut self, dx: f32, dy: f32) -> Vec<(PublicKey, Place)> {
        let snap = |value: f32| (value * 4.0).round() / 4.0;
        for desk in &mut self.desks {
            if self.chosen.contains(&desk.pc.key) {
                desk.place = Place { x: snap(desk.place.x + dx), y: snap(desk.place.y + dy) };
            }
        }
        // Keep the plan against the top left corner.
        let least = |axis: fn(&Desk) -> f32| self.desks.iter().map(axis).fold(0.0, f32::min);
        let (left, top) = (least(|d| d.place.x), least(|d| d.place.y));
        for desk in &mut self.desks {
            desk.place = Place { x: desk.place.x - left, y: desk.place.y - top };
        }
        self.refilter();
        self.places()
    }

    /// Lines the shown desks up in rows, sorted by name.
    pub fn tidy(&mut self) -> Vec<(PublicKey, Place)> {
        let mut order = self.shown.clone();
        order.sort_by(|&a, &b| natural(self.desks[a].pc.label(), self.desks[b].pc.label()));
        let hidden: Vec<Place> = (0..self.desks.len())
            .filter(|index| !order.contains(index))
            .map(|index| self.desks[index].place)
            .collect();
        let mut free = FreePlaces::new(hidden.into_iter());
        for index in order {
            self.desks[index].place = free.next();
        }
        self.refilter();
        self.places()
    }

    fn places(&self) -> Vec<(PublicKey, Place)> {
        self.desks.iter().map(|desk| (desk.pc.key, desk.place)).collect()
    }

    /// How far the plan reaches, counted in desks.
    pub fn plan_size(&self) -> (f32, f32) {
        let most = |axis: fn(&Desk) -> f32| self.shown().map(axis).fold(0.0, f32::max) + 1.0;
        (most(|desk| desk.place.x), most(|desk| desk.place.y))
    }

    /// The widest tile that still shows everyone without scrolling.
    pub fn fit(&self, at: &Metrics) -> f32 {
        let count = self.shown.len();
        if count == 0 {
            return at.tile.max(SMALLEST_TILE);
        }
        let inner_width = at.width - 2.0 * at.margin + GAP;
        let inner_height = at.height - 2.0 * at.margin - at.head + GAP;
        let widest = |columns: f32, rows: f32| {
            let by_width = inner_width / columns - GAP;
            let with_picture = by_width.min((inner_height / rows - 45.0 - GAP) / 0.625 + 10.0);
            if with_picture >= PICTURE_FROM {
                with_picture
            } else {
                // Without pictures the height no longer depends on the width.
                by_width.min(PICTURE_FROM - 1.0)
            }
        };
        let tile = if self.grid {
            (1..=count)
                .map(|columns| widest(columns as f32, count.div_ceil(columns) as f32))
                .fold(0.0, f32::max)
        } else {
            let (columns, rows) = self.plan_size();
            widest(columns, rows)
        };
        tile.floor().clamp(SMALLEST_TILE, LARGEST_TILE)
    }

    /// Every group, including the ones that only contain other groups.
    pub fn groups(&self) -> Vec<Vec<String>> {
        let mut groups = BTreeSet::new();
        for desk in &self.desks {
            for depth in 1..=desk.pc.group.len() {
                groups.insert(desk.pc.group[..depth].to_vec());
            }
        }
        groups.into_iter().collect()
    }

    pub fn count(&self) -> usize {
        self.desks.len()
    }

    pub fn online_count(&self) -> usize {
        self.desks.iter().filter(|desk| desk.link == LinkState::Online).count()
    }

    pub fn views(
        &self,
        now: Timestamp,
        zone: &TimeZone,
        picture: impl Fn(&PublicKey) -> Image,
        face: impl Fn(&PublicKey) -> Image,
    ) -> Vec<DeskView> {
        self.shown()
            .map(|desk| {
                let status = desk.status.as_ref();
                DeskView {
                    id: desk.id,
                    name: desk.pc.label().into(),
                    note: desk.note(now, zone).into(),
                    state: desk.state(now, self.paused),
                    picture: picture(&desk.pc.key),
                    x: desk.place.x,
                    y: desk.place.y,
                    selected: self.chosen.contains(&desk.pc.key),
                    current: self.current == Some(desk.pc.key),
                    hand: desk.hand.is_some(),
                    eyes_up: status.is_some_and(|status| status.eyes_up),
                    locked: status.is_some_and(|status| status.locked),
                    controlled: status.is_some_and(|status| status.controlled_by.is_some()),
                    leaving: match desk.power.countdown(now) {
                        Some((_, seconds)) => leaving::countdown(seconds).into(),
                        None => Default::default(),
                    },
                    moving: desk.moving.unwrap_or(-1.0),
                    ruled: desk.standing(now).is_some_and(|rules| rules.applies()),
                    tape: desk.tape,
                    voice: desk.voice,
                    camera: desk.camera,
                    face: face(&desk.pc.key),
                    gone: desk.gone.badge.as_str().into(),
                    gone_short: desk.gone.small_badge.as_str().into(),
                }
            })
            .collect()
    }

    /// Who needs the teacher, most urgent first. It covers every desk, also the
    /// ones a filter hides.
    pub fn needs(&self, now: Timestamp, zone: &TimeZone) -> Vec<NeedView> {
        let view = |desk: &Desk, note: String, kind: NeedKind| NeedView {
            id: desk.id,
            title: desk.pc.label().into(),
            note: note.into(),
            state: desk.state(now, false),
            kind,
        };
        let mut hands: Vec<(Timestamp, &Desk)> =
            self.desks.iter().filter_map(|desk| Some((desk.hand?, desk))).collect();
        hands.sort_by_key(|(since, _)| *since);
        let online = || self.desks.iter().filter(|desk| desk.link == LinkState::Online);
        let mut tries: Vec<(Timestamp, String, &Desk)> = online()
            .filter_map(|desk| {
                let (at, what) = desk.rules.try_of_late(now, zone)?;
                Some((at, what, desk))
            })
            .collect();
        tries.sort_by_key(|(at, ..)| std::cmp::Reverse(*at));
        let problems = online().filter_map(|desk| {
            let first = desk.rules.problems().first()?;
            Some(view(desk, first.clone(), NeedKind::Problem))
        });
        let mut lost: Vec<(Timestamp, &Desk)> = self
            .desks
            .iter()
            .filter(|desk| desk.link == LinkState::Offline)
            .filter(|desk| desk.power.away(now).is_none())
            .filter_map(|desk| Some((desk.lost?, desk)))
            .collect();
        lost.sort_by_key(|(since, _)| std::cmp::Reverse(*since));

        let raised = hands.into_iter().map(|(since, desk)| {
            let waited = now.duration_since(since).as_secs();
            let note = if waited < 60 {
                "Hand up".to_owned()
            } else {
                format!("Hand up for {}", minutes(waited))
            };
            view(desk, note, NeedKind::Hand)
        });
        let tried = tries.into_iter().map(|(_, what, desk)| view(desk, what, NeedKind::Blocked));
        let gone = lost.into_iter().map(|(at, desk)| {
            view(desk, format!("Lost connection at {}", clock(at, zone)), NeedKind::Desk)
        });
        let outdated = self
            .desks
            .iter()
            .filter(|desk| desk.link == LinkState::Incompatible)
            .map(|desk| view(desk, "Needs a Roomwright update".to_owned(), NeedKind::Desk));
        let robbed = self
            .desks
            .iter()
            .filter(|desk| !desk.gone.parts.is_empty())
            .map(|desk| view(desk, format!("Missing: {}", desk.gone.parts), NeedKind::Gone));
        raised.chain(robbed).chain(tried).chain(problems).chain(gone).chain(outdated).collect()
    }

    pub fn selection(&self, now: Timestamp, zone: &TimeZone) -> SelectionView {
        let chosen: Vec<&Desk> =
            self.shown().filter(|desk| self.chosen.contains(&desk.pc.key)).collect();
        let online = chosen.iter().filter(|desk| desk.link == LinkState::Online).count();
        let asleep = chosen.iter().filter(|desk| desk.can_be_woken()).count() as i32;
        let facts = |facts: Vec<FactView>| ModelRc::new(VecModel::from(facts));
        match chosen.as_slice() {
            [] => SelectionView::default(),
            [desk] => SelectionView {
                count: 1,
                online: online as i32,
                asleep,
                title: desk.pc.label().into(),
                subtitle: match desk.link {
                    LinkState::Online => "Connected",
                    LinkState::Offline => match desk.power.away(now) {
                        Some(Away::Off) => "Switched off",
                        Some(Away::Asleep) => "Asleep",
                        Some(Away::Starting) => "Starting",
                        None if self.server_of(desk).is_some_and(Desk::is_connected) => {
                            "Signed out"
                        }
                        None => "Not connected",
                    },
                    LinkState::Incompatible => "Needs a Roomwright update",
                }
                .into(),
                facts: facts(self.about(desk, now, zone)),
            },
            many => SelectionView {
                count: many.len() as i32,
                online: online as i32,
                asleep,
                title: format!("{} desks", many.len()).into(),
                subtitle: if online == many.len() {
                    "All connected".into()
                } else {
                    format!("{online} of {} connected", many.len()).into()
                },
                facts: facts(Vec::new()),
            },
        }
    }
}

impl Room {
    /// Where this student works, if that is a server and not a PC of their own.
    fn server_of(&self, desk: &Desk) -> Option<&Desk> {
        let server = desk.pc.server?;
        self.desks.iter().find(|other| other.pc.key == server)
    }

    fn about(&self, desk: &Desk, now: Timestamp, zone: &TimeZone) -> Vec<FactView> {
        let mut facts = Vec::new();
        let mut add = |label: &str, value: String| {
            if !value.is_empty() {
                facts.push(FactView { label: label.into(), value: value.into() });
            }
        };
        match self.server_of(desk) {
            Some(server) => add("Server", server.pc.label().into()),
            None => add("PC", desk.pc.name.clone()),
        }
        add("Missing", desk.gone.parts.clone());
        if let Some(status) = &desk.status {
            add("Signed in", status.user.clone().unwrap_or_else(|| "Nobody".into()));
            add("Using", status.active_app.clone().unwrap_or_default());
            if status.idle_seconds >= IDLE_AFTER {
                add("Idle for", minutes(i64::from(status.idle_seconds)));
            }
            add("Helped by", status.controlled_by.clone().unwrap_or_default());
            let who = |matches: fn(&TeacherHere) -> bool| {
                let teachers = status.teachers.iter().filter(|teacher| matches(teacher));
                names_in_words(teachers.map(|teacher| teacher.name.as_str()))
            };
            add("Colleagues", who(|_| true));
            add("Locked by", who(|teacher| teacher.locks_input));
            add("Eyes up by", who(|teacher| teacher.eyes_up));
            add("Screen from", who(|teacher| teacher.shares));
        }
        for (label, value) in desk.rules.facts(desk.link == LinkState::Online, now, zone) {
            add(label, value);
        }
        let set_by = desk.rules.set_by().filter(|from| *from != self.teacher);
        add("Rules from", set_by.unwrap_or_default().to_owned());
        if let Some(status) = &desk.status {
            let screens: Vec<String> =
                status.monitors.iter().map(|m| format!("{} × {}", m.width, m.height)).collect();
            add("Screens", screens.join(", "));
        }
        add("Group", desk.pc.group.join(" / "));
        add("Address", desk.pc.address.clone().unwrap_or_default());
        facts
    }
}

pub(crate) fn clock(at: Timestamp, zone: &TimeZone) -> String {
    at.to_zoned_datetime(zone.clone()).strftime("%H:%M").to_string()
}

fn minutes(seconds: i64) -> String {
    match seconds / 60 {
        ..=1 => "1 minute".into(),
        minutes @ 2..=59 => format!("{minutes} minutes"),
        minutes if minutes < 120 => "1 hour".into(),
        minutes => format!("{} hours", minutes / 60),
    }
}

/// "Ms Berg", "Ms Berg and Mr Lind" or "Ms Berg, Mr Lind and Ms Okonkwo".
fn names_in_words<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let names: Vec<&str> = names.into_iter().collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

/// Splits "Year 8 / Set 2" into its groups.
pub fn parse_group(text: &str) -> Vec<String> {
    text.split('/').map(str::trim).filter(|part| !part.is_empty()).map(str::to_owned).collect()
}

/// Compares names the way people do, so LAB-9 comes before LAB-10.
pub(crate) fn natural(a: &str, b: &str) -> Ordering {
    let (mut left, mut right) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let (Some(&x), Some(&y)) = (left.peek(), right.peek()) else {
            return left.peek().is_some().cmp(&right.peek().is_some()).then_with(|| a.cmp(b));
        };
        let order = if x.is_ascii_digit() && y.is_ascii_digit() {
            let number = |text: &mut std::iter::Peekable<std::str::Chars>| {
                let mut digits = String::new();
                while let Some(digit) = text.next_if(char::is_ascii_digit) {
                    digits.push(digit);
                }
                digits.trim_start_matches('0').to_owned()
            };
            let (x, y) = (number(&mut left), number(&mut right));
            x.len().cmp(&y.len()).then(x.cmp(&y))
        } else {
            left.next();
            right.next();
            x.to_lowercase().cmp(y.to_lowercase())
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// Hands out empty places, row by row.
struct FreePlaces {
    taken: Vec<Place>,
    next: usize,
}

impl FreePlaces {
    fn new(taken: impl Iterator<Item = Place>) -> Self {
        Self { taken: taken.collect(), next: 0 }
    }

    fn next(&mut self) -> Place {
        loop {
            let place = Place {
                x: (self.next % DESKS_PER_ROW) as f32,
                y: (self.next / DESKS_PER_ROW) as f32,
            };
            self.next += 1;
            let clash =
                |other: &Place| (other.x - place.x).abs() < 1.0 && (other.y - place.y).abs() < 1.0;
            if !self.taken.iter().any(clash) {
                return place;
            }
        }
    }
}

#[cfg(test)]
#[path = "room_tests.rs"]
mod tests;
