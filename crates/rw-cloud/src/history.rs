//! One history for several consoles, in a PostgreSQL database that the school runs.
//!
//! Everything has a key that every console writes the same way. So it doesn't matter if
//! something is sent twice, or if two consoles look after the same PC.

use std::ops::Range;

use rw_proto::{PageSeen, PublicKey, UsageNote, Used};

use crate::{
    DatabaseError, DatabaseSettings, Secret,
    postgres::{Database, Row, list, numbers},
};

/// So many notes or actions at most go in one step.
pub const SHARED_AT_ONCE: usize = 2_000;
/// The last moment that is asked for, in milliseconds since 1970: the year 9999.
const LAST_MOMENT: i64 = 253_402_300_799_000;
/// Notes are about a few minutes. One that began earlier than this before some time
/// ended before it as well.
const LONGEST_NOTE: i64 = 60 * 60 * 1000;

pub(crate) const MISSING: &str = "\
SELECT count(*) FROM (VALUES ('roomwright_pcs'), ('roomwright_usage'), ('roomwright_actions')) \
AS wanted(called) WHERE to_regclass(wanted.called) IS NULL";

/// Two consoles may come at the same time, so the first one holds the door.
pub(crate) const MAKE: &str = "\
SELECT pg_advisory_xact_lock(7256379001);
CREATE TABLE IF NOT EXISTS roomwright_pcs (
    pc text PRIMARY KEY,
    name text NOT NULL,
    desk text NOT NULL,
    room text NOT NULL,
    updated timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS roomwright_usage (
    pc text NOT NULL,
    began timestamptz NOT NULL,
    number bigint NOT NULL,
    ended timestamptz NOT NULL,
    account text NOT NULL,
    kind text NOT NULL,
    name text,
    file text,
    address text,
    title text,
    arrived boolean,
    front_ms bigint,
    active_ms bigint,
    started bigint,
    processor_ms bigint,
    memory bigint,
    PRIMARY KEY (pc, began, number)
);
CREATE INDEX IF NOT EXISTS roomwright_usage_by_time ON roomwright_usage (began);
CREATE TABLE IF NOT EXISTS roomwright_actions (
    console text NOT NULL,
    happened timestamptz NOT NULL,
    number bigint NOT NULL,
    teacher text NOT NULL,
    target text NOT NULL,
    action text NOT NULL,
    detail text NOT NULL,
    refused text,
    PRIMARY KEY (console, happened, number)
);
CREATE INDEX IF NOT EXISTS roomwright_actions_by_time ON roomwright_actions (happened);";

pub(crate) const RIGHTS: &str = "\
SELECT has_table_privilege('roomwright_usage', 'INSERT') \
AND has_table_privilege('roomwright_actions', 'INSERT') \
AND has_table_privilege('roomwright_pcs', 'INSERT') \
AND has_table_privilege('roomwright_pcs', 'UPDATE') \
AND has_table_privilege('roomwright_pcs', 'SELECT'), \
has_table_privilege('roomwright_usage', 'SELECT') \
AND has_table_privilege('roomwright_actions', 'SELECT'), \
has_table_privilege('roomwright_usage', 'DELETE') \
AND has_table_privilege('roomwright_actions', 'DELETE')";

pub(crate) const TELL_PCS: &str = "\
INSERT INTO roomwright_pcs (pc, name, desk, room) \
SELECT * FROM unnest($1::text[], $2::text[], $3::text[], $4::text[]) \
ON CONFLICT (pc) DO UPDATE SET name = excluded.name, desk = excluded.desk, \
room = excluded.room, updated = now()";

pub(crate) const ADD_NOTES: &str = "\
INSERT INTO roomwright_usage (pc, began, number, ended, account, kind, name, file, address, \
title, arrived, front_ms, active_ms, started, processor_ms, memory) \
SELECT pc, to_timestamp(began / 1000.0), number, to_timestamp(ended / 1000.0), account, kind, \
name, file, address, title, arrived, front, active, started, processor, memory \
FROM unnest($1::text[], $2::bigint[], $3::bigint[], $4::bigint[], $5::text[], $6::text[], \
$7::text[], $8::text[], $9::text[], $10::text[], $11::boolean[], $12::bigint[], $13::bigint[], \
$14::bigint[], $15::bigint[], $16::bigint[]) AS new(pc, began, number, ended, account, kind, \
name, file, address, title, arrived, front, active, started, processor, memory) \
ON CONFLICT DO NOTHING";

pub(crate) const ADD_ACTIONS: &str = "\
INSERT INTO roomwright_actions (console, happened, number, teacher, target, action, detail, \
refused) SELECT $1::text, to_timestamp(happened / 1000.0), number, teacher, target, action, \
detail, refused FROM unnest($2::bigint[], $3::bigint[], $4::text[], $5::text[], $6::text[], \
$7::text[], $8::text[]) AS new(happened, number, teacher, target, action, detail, refused) \
ON CONFLICT DO NOTHING";

pub(crate) const READ_PCS: &str = "SELECT pc, name, desk, room FROM roomwright_pcs ORDER BY pc";

pub(crate) const READ_NOTES: &str = "\
SELECT pc, (extract(epoch FROM began) * 1000)::bigint, (extract(epoch FROM ended) * 1000)::bigint, \
account, kind, name, file, address, title, arrived, front_ms, active_ms, started, processor_ms, \
memory FROM roomwright_usage WHERE began >= to_timestamp($1::bigint / 1000.0) \
AND began < to_timestamp($2::bigint / 1000.0) AND ended >= to_timestamp($3::bigint / 1000.0) \
ORDER BY began, pc, number";

pub(crate) const READ_ACTIONS: &str = "\
SELECT (extract(epoch FROM happened) * 1000)::bigint, number, teacher, target, action, detail, \
refused FROM roomwright_actions WHERE happened >= to_timestamp($1::bigint / 1000.0) \
AND happened < to_timestamp($2::bigint / 1000.0) ORDER BY happened DESC, number DESC \
LIMIT $3::bigint";

pub(crate) const FORGET_NOTES: &str = "\
DELETE FROM roomwright_usage WHERE pc = ANY($1::text[]) \
AND began < to_timestamp($2::bigint / 1000.0)";

pub(crate) const FORGET_ACTIONS: &str = "\
DELETE FROM roomwright_actions WHERE console = $1::text \
AND happened < to_timestamp($2::bigint / 1000.0)";

/// A note, the PC that it comes from, and its number there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedNote {
    pub pc: PublicKey,
    pub number: u64,
    pub note: UsageNote,
}

/// What a teacher did, or tried to do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SharedAction {
    /// In milliseconds since 1970.
    pub at: i64,
    /// Tells actions apart that share a moment.
    pub number: u32,
    pub teacher: String,
    pub target: String,
    pub action: String,
    pub detail: String,
    /// Why it wasn't done.
    pub refused: Option<String>,
}

/// What a PC is called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedPc {
    pub pc: PublicKey,
    /// By Windows.
    pub name: String,
    /// On its desk.
    pub desk: String,
    /// The group that it is in, such as "Year 8 / Set 1".
    pub room: String,
}

/// What the account may do in the database.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rights {
    pub write: bool,
    pub read: bool,
    pub delete: bool,
}

/// A connection to the shared history. After an error, a new one is needed.
pub struct SharedHistory {
    database: Database,
}

fn moment(ms: i64) -> String {
    ms.clamp(0, LAST_MOMENT).to_string()
}

/// How a note looks in the table.
#[derive(Default)]
struct Columns {
    kind: &'static str,
    name: Option<String>,
    file: Option<String>,
    address: Option<String>,
    title: Option<String>,
    arrived: Option<bool>,
    front: Option<i64>,
    active: Option<i64>,
    started: Option<i64>,
    processor: Option<i64>,
    memory: Option<i64>,
}

impl Columns {
    fn of(used: &Used) -> Self {
        let number = |number: &u32| Some(i64::from(*number));
        match used {
            Used::Pc { arrived, active } => Self {
                kind: "pc",
                arrived: Some(*arrived),
                active: number(active),
                ..Self::default()
            },
            Used::Program { name, file, front, active } => Self {
                kind: "program",
                name: Some(name.clone()),
                file: Some(file.clone()),
                front: number(front),
                active: number(active),
                ..Self::default()
            },
            Used::Site { site, page, front, active } => Self {
                kind: "website",
                name: Some(site.clone()),
                address: page.as_ref().map(|page| page.address.clone()),
                title: page.as_ref().map(|page| page.title.clone()),
                front: number(front),
                active: number(active),
                ..Self::default()
            },
            Used::Process { name, file, started, processor, memory } => Self {
                kind: "process",
                name: Some(name.clone()),
                file: Some(file.clone()),
                started: number(started),
                processor: number(processor),
                memory: Some(i64::try_from(*memory).unwrap_or(i64::MAX)),
                ..Self::default()
            },
        }
    }
}

/// Reads a note from its row. A later version may write kinds that this one doesn't know.
fn note(row: &Row<'_>) -> Option<(PublicKey, UsageNote)> {
    let [pc, began, ended, user, kind, name, file, address, title, rest @ ..] = row else {
        return None;
    };
    let [arrived, front, active, started, processor, memory] = rest else { return None };
    let text = |value: &Option<&str>| value.unwrap_or_default().to_owned();
    let number = |value: &Option<&str>| -> u32 {
        value.and_then(|value| value.parse().ok()).unwrap_or_default()
    };
    let used = match (*kind)? {
        "pc" => Used::Pc { arrived: *arrived == Some("t"), active: number(active) },
        "program" => Used::Program {
            name: text(name),
            file: text(file),
            front: number(front),
            active: number(active),
        },
        "website" => Used::Site {
            site: text(name),
            page: address.map(|_| PageSeen { address: text(address), title: text(title) }),
            front: number(front),
            active: number(active),
        },
        "process" => Used::Process {
            name: text(name),
            file: text(file),
            started: number(started),
            processor: number(processor),
            memory: memory.and_then(|memory| memory.parse().ok()).unwrap_or_default(),
        },
        _ => return None,
    };
    let (began, ended) = ((*began)?.parse().ok()?, (*ended)?.parse().ok()?);
    Some((PublicKey::from_hex((*pc)?)?, UsageNote { user: text(user), began, ended, used }))
}

fn action(row: &Row<'_>) -> Option<SharedAction> {
    let [at, number, teacher, target, action, detail, refused] = row else { return None };
    let text = |value: &Option<&str>| value.unwrap_or_default().to_owned();
    Some(SharedAction {
        at: (*at)?.parse().ok()?,
        number: (*number)?.parse().ok()?,
        teacher: text(teacher),
        target: text(target),
        action: text(action),
        detail: text(detail),
        refused: refused.map(str::to_owned),
    })
}

impl SharedHistory {
    /// Connects, and makes the tables if there are none yet.
    pub fn open(settings: &DatabaseSettings, password: &Secret) -> Result<Self, DatabaseError> {
        let mut shared = Self { database: Database::connect(settings, password)? };
        if shared.count(MISSING, &[])? > 0 {
            shared.database.run(MAKE).map_err(|error| match error {
                error if error.is("42501") => DatabaseError::NoTables,
                error => error,
            })?;
        }
        Ok(shared)
    }

    /// The only number that this question is answered with.
    fn count(&mut self, question: &str, values: &[Option<&str>]) -> Result<u64, DatabaseError> {
        let mut count = None;
        self.database.ask(question, values, |row| {
            count = row.first().copied().flatten().and_then(|count| count.parse().ok());
        })?;
        count.ok_or(DatabaseError::NotUnderstood)
    }

    pub fn rights(&mut self) -> Result<Rights, DatabaseError> {
        let mut rights = Rights::default();
        self.database.ask(RIGHTS, &[], |row| {
            let is_given = |index: usize| row.get(index) == Some(&Some("t"));
            rights = Rights { write: is_given(0), read: is_given(1), delete: is_given(2) };
        })?;
        Ok(rights)
    }

    /// Tells what PCs are called. Whoever told it last is right.
    pub fn tell_pcs(&mut self, pcs: &[SharedPc]) -> Result<(), DatabaseError> {
        if pcs.is_empty() {
            return Ok(());
        }
        let columns = [
            list(pcs.iter().map(|it| Some(it.pc.to_hex()))),
            list(pcs.iter().map(|it| Some(&it.name))),
            list(pcs.iter().map(|it| Some(&it.desk))),
            list(pcs.iter().map(|it| Some(&it.room))),
        ];
        self.database.ask(TELL_PCS, &columns.each_ref().map(|it| Some(it.as_str())), |_| {})?;
        Ok(())
    }

    /// Adds notes, and leaves out those that are there already. Returns how many are new.
    pub fn add_notes(&mut self, notes: &[SharedNote]) -> Result<u64, DatabaseError> {
        if notes.is_empty() {
            return Ok(0);
        }
        let columns: Vec<Columns> = notes.iter().map(|it| Columns::of(&it.note.used)).collect();
        let texts = |text: fn(&Columns) -> &Option<String>| {
            list(columns.iter().map(|column| text(column).as_ref()))
        };
        let sizes = |size: fn(&Columns) -> Option<i64>| numbers(columns.iter().map(size));
        let arrived = columns.iter().map(|it| it.arrived.map(|it| if it { "t" } else { "f" }));
        let values = [
            list(notes.iter().map(|it| Some(it.pc.to_hex()))),
            numbers(notes.iter().map(|it| Some(it.note.began.clamp(0, LAST_MOMENT)))),
            numbers(notes.iter().map(|it| Some(it.number as i64))),
            numbers(notes.iter().map(|it| Some(it.note.ended.clamp(0, LAST_MOMENT)))),
            list(notes.iter().map(|it| Some(&it.note.user))),
            list(columns.iter().map(|it| Some(it.kind))),
            texts(|it| &it.name),
            texts(|it| &it.file),
            texts(|it| &it.address),
            texts(|it| &it.title),
            list(arrived),
            sizes(|it| it.front),
            sizes(|it| it.active),
            sizes(|it| it.started),
            sizes(|it| it.processor),
            sizes(|it| it.memory),
        ];
        self.database.ask(ADD_NOTES, &values.each_ref().map(|it| Some(it.as_str())), |_| {})
    }

    /// Adds what was done at this console, and leaves out what is there already.
    pub fn add_actions(
        &mut self,
        console: &PublicKey,
        actions: &[SharedAction],
    ) -> Result<u64, DatabaseError> {
        if actions.is_empty() {
            return Ok(0);
        }
        let values = [
            console.to_hex(),
            numbers(actions.iter().map(|it| Some(it.at.clamp(0, LAST_MOMENT)))),
            numbers(actions.iter().map(|it| Some(i64::from(it.number)))),
            list(actions.iter().map(|it| Some(&it.teacher))),
            list(actions.iter().map(|it| Some(&it.target))),
            list(actions.iter().map(|it| Some(&it.action))),
            list(actions.iter().map(|it| Some(&it.detail))),
            list(actions.iter().map(|it| it.refused.as_ref())),
        ];
        self.database.ask(ADD_ACTIONS, &values.each_ref().map(|it| Some(it.as_str())), |_| {})
    }

    pub fn pcs(&mut self) -> Result<Vec<SharedPc>, DatabaseError> {
        let mut pcs = Vec::new();
        self.database.ask(READ_PCS, &[], |row| {
            if let [Some(pc), Some(name), Some(desk), Some(room)] = row
                && let Some(pc) = PublicKey::from_hex(pc)
            {
                let [name, desk, room] = [name, desk, room].map(|text| (*text).to_owned());
                pcs.push(SharedPc { pc, name, desk, room });
            }
        })?;
        Ok(pcs)
    }

    /// Hands over every note that has to do with this time, the oldest first.
    pub fn each_note(
        &mut self,
        time: Range<i64>,
        mut take: impl FnMut(PublicKey, UsageNote),
    ) -> Result<(), DatabaseError> {
        if time.is_empty() {
            return Ok(());
        }
        let first = moment(time.start.saturating_sub(LONGEST_NOTE));
        let (start, end) = (moment(time.start), moment(time.end));
        let values = [Some(first.as_str()), Some(&end), Some(&start)];
        self.database.ask(READ_NOTES, &values, |row| {
            if let Some((pc, note)) = note(row) {
                take(pc, note);
            }
        })?;
        Ok(())
    }

    /// What was done in this time at any console, the latest first.
    pub fn actions(
        &mut self,
        time: Range<i64>,
        most: usize,
    ) -> Result<Vec<SharedAction>, DatabaseError> {
        let (start, end, most) = (moment(time.start), moment(time.end), most.to_string());
        let mut actions = Vec::new();
        self.database.ask(
            READ_ACTIONS,
            &[Some(start.as_str()), Some(&end), Some(&most)],
            |row| actions.extend(action(row)),
        )?;
        Ok(actions)
    }

    /// Deletes notes of these PCs that began before this moment.
    pub fn forget_notes(&mut self, pcs: &[PublicKey], before: i64) -> Result<u64, DatabaseError> {
        if pcs.is_empty() {
            return Ok(0);
        }
        let (pcs, before) = (list(pcs.iter().map(|pc| Some(pc.to_hex()))), moment(before));
        self.database.ask(FORGET_NOTES, &[Some(pcs.as_str()), Some(&before)], |_| {})
    }

    /// Deletes what was done at this console before this moment.
    pub fn forget_actions(
        &mut self,
        console: &PublicKey,
        before: i64,
    ) -> Result<u64, DatabaseError> {
        let (console, before) = (console.to_hex(), moment(before));
        self.database.ask(FORGET_ACTIONS, &[Some(console.as_str()), Some(&before)], |_| {})
    }
}
