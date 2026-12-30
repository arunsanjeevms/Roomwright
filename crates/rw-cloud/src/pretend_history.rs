//! A made-up database on this PC, for tests and for the practice class. It keeps a shared
//! history in memory, and only understands the questions that are asked about one.

use std::{
    collections::BTreeMap,
    io::{BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use crate::{
    DatabaseSettings, Secret,
    history::{
        ADD_ACTIONS, ADD_NOTES, FORGET_ACTIONS, FORGET_NOTES, MAKE, MISSING, READ_ACTIONS,
        READ_NOTES, READ_PCS, RIGHTS, TELL_PCS,
    },
    postgres::{ENCRYPT, Messages, put_text},
    scram::{Judge, Scram},
};

type Values = Vec<Option<String>>;

#[derive(Default)]
struct Memory {
    password: Secret,
    has_tables: bool,
    /// By when they began, their PC and their number: the rest of the row.
    notes: BTreeMap<(i64, String, i64), Values>,
    /// By when they happened, their number and their console.
    actions: BTreeMap<(i64, i64, String), Values>,
    pcs: BTreeMap<String, Values>,
    refusal: Option<(String, String)>,
    /// Text that nobody can store here.
    odd: Option<String>,
    only_writes: bool,
    visits: usize,
}

/// Runs until it is dropped.
pub struct PretendDatabase {
    address: SocketAddr,
    memory: Arc<Mutex<Memory>>,
    is_over: Arc<AtomicBool>,
}

fn lock(memory: &Mutex<Memory>) -> MutexGuard<'_, Memory> {
    memory.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PretendDatabase {
    /// # Panics
    /// If this PC has no port left.
    pub fn start(password: &Secret) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this PC");
        let address = listener.local_addr().expect("the port that was just opened");
        let memory = Memory { password: password.clone(), ..Memory::default() };
        let (memory, is_over) = (Arc::new(Mutex::new(memory)), Arc::<AtomicBool>::default());
        let (theirs, end) = (Arc::clone(&memory), Arc::clone(&is_over));
        thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                if end.load(Ordering::Relaxed) {
                    return;
                }
                let memory = Arc::clone(&theirs);
                // Whoever hangs up early has nothing left to hear.
                thread::spawn(move || drop(Visit::new(stream, memory).serve()));
            }
        });
        Self { address, memory, is_over }
    }

    /// How to reach it.
    pub fn settings(&self) -> DatabaseSettings {
        DatabaseSettings {
            address: self.address.to_string(),
            database: "roomwright".into(),
            user: "roomwright".into(),
            certificate: String::new(),
        }
    }

    pub fn notes(&self) -> usize {
        lock(&self.memory).notes.len()
    }

    /// Who did what to whom, the oldest first.
    pub fn actions(&self) -> Vec<[String; 3]> {
        let memory = lock(&self.memory);
        let text = |row: &Values, index: usize| row[index].clone().unwrap_or_default();
        memory.actions.values().map(|row| [text(row, 0), text(row, 2), text(row, 1)]).collect()
    }

    /// What the PCs are called on their desks.
    pub fn desks(&self) -> Vec<String> {
        lock(&self.memory).pcs.values().filter_map(|row| row[2].clone()).collect()
    }

    /// How often somebody has signed in.
    pub fn visits(&self) -> usize {
        lock(&self.memory).visits
    }

    /// Answers every question with this from now on.
    pub fn refuse(&self, code: &str, words: &str) {
        lock(&self.memory).refusal = Some((code.to_owned(), words.to_owned()));
    }

    pub fn accept(&self) {
        lock(&self.memory).refusal = None;
    }

    /// Takes nothing that has this text in it.
    pub fn refuse_text(&self, odd: &str) {
        lock(&self.memory).odd = Some(odd.to_owned());
    }

    /// Nobody may read or delete anything from now on.
    pub fn allow_only_writing(&self) {
        lock(&self.memory).only_writes = true;
    }
}

impl Drop for PretendDatabase {
    fn drop(&mut self) {
        self.is_over.store(true, Ordering::Relaxed);
        // It wakes up only when somebody comes.
        let _ = TcpStream::connect(self.address);
    }
}

struct Visit {
    stream: BufReader<TcpStream>,
    memory: Arc<Mutex<Memory>>,
}

type Refused = (String, String);

impl Visit {
    fn new(stream: TcpStream, memory: Arc<Mutex<Memory>>) -> Self {
        Self { stream: BufReader::new(stream), memory }
    }

    fn body(&mut self) -> std::io::Result<Vec<u8>> {
        let mut length = [0; 4];
        self.stream.read_exact(&mut length)?;
        let mut body = vec![0; (u32::from_be_bytes(length) as usize).saturating_sub(4)];
        self.stream.read_exact(&mut body)?;
        Ok(body)
    }

    fn message(&mut self) -> std::io::Result<(u8, Vec<u8>)> {
        let mut kind = [0];
        self.stream.read_exact(&mut kind)?;
        Ok((kind[0], self.body()?))
    }

    fn say(&mut self, kind: u8, write: impl FnOnce(&mut Vec<u8>)) -> std::io::Result<()> {
        let mut message = Messages::default();
        message.add(Some(kind), write);
        self.stream.get_mut().write_all(&message.0)
    }

    fn refuse(&mut self, (code, words): &Refused) -> std::io::Result<()> {
        self.say(b'E', |it| {
            for (kind, text) in [(b'S', "ERROR"), (b'C', code), (b'M', words)] {
                it.push(kind);
                put_text(it, text);
            }
            it.push(0);
        })
    }

    fn sign_in(&mut self) -> std::io::Result<bool> {
        while self.body()?.starts_with(&ENCRYPT.to_be_bytes()) {
            self.stream.get_mut().write_all(b"N")?;
        }
        let password = lock(&self.memory).password.clone();
        self.say(b'R', |it| {
            it.extend(10_u32.to_be_bytes());
            put_text(it, Scram::NAME);
            it.push(0);
        })?;
        let (_, first) = self.message()?;
        // The name of the way, a zero, a length, and then the greeting.
        let greeting = first.get(Scram::NAME.len() + 5..).unwrap_or_default();
        let Some(judge) = Judge::new(&String::from_utf8_lossy(greeting), &password) else {
            return Ok(false);
        };
        self.say(b'R', |it| {
            it.extend(11_u32.to_be_bytes());
            it.extend(judge.question().bytes());
        })?;
        let (_, answer) = self.message()?;
        let Some(proof) = judge.check(&String::from_utf8_lossy(&answer)) else {
            self.refuse(&("28P01".into(), "password authentication failed".into()))?;
            return Ok(false);
        };
        self.say(b'R', |it| {
            it.extend(12_u32.to_be_bytes());
            it.extend(proof.bytes());
        })?;
        self.say(b'R', |it| it.extend([0; 4]))?;
        lock(&self.memory).visits += 1;
        self.ready()?;
        Ok(true)
    }

    fn ready(&mut self) -> std::io::Result<()> {
        self.say(b'Z', |it| it.push(b'I'))
    }

    fn serve(mut self) -> std::io::Result<()> {
        if !self.sign_in()? {
            return Ok(());
        }
        let (mut question, mut values) = (String::new(), Values::new());
        loop {
            let (kind, body) = self.message()?;
            match kind {
                b'P' => {
                    let mut texts = body.split(|byte| *byte == 0).skip(1);
                    question = String::from_utf8_lossy(texts.next().unwrap_or_default()).into();
                }
                b'B' => values = read_values(&body).unwrap_or_default(),
                b'E' => {
                    let answer = lock(&self.memory).answer(&question, &values);
                    self.tell(answer)?;
                }
                b'Q' => {
                    let is_ours = body.strip_suffix(&[0]) == Some(MAKE.as_bytes());
                    let answer = {
                        let mut memory = lock(&self.memory);
                        memory.has_tables |= is_ours;
                        memory.refusal.clone().map_or(Ok((Vec::new(), 0)), Err)
                    };
                    self.tell(answer)?;
                    self.ready()?;
                }
                b'S' => self.ready()?,
                b'X' => return Ok(()),
                _ => {}
            }
        }
    }

    fn tell(&mut self, answer: Result<(Vec<Values>, usize), Refused>) -> std::io::Result<()> {
        let (rows, count) = match answer {
            Ok(answer) => answer,
            Err(refused) => return self.refuse(&refused),
        };
        for row in rows {
            self.say(b'D', |it| {
                it.extend((row.len() as u16).to_be_bytes());
                for value in row {
                    match value {
                        None => it.extend((-1_i32).to_be_bytes()),
                        Some(value) => {
                            it.extend((value.len() as u32).to_be_bytes());
                            it.extend(value.bytes());
                        }
                    }
                }
            })?;
        }
        self.say(b'C', |it| put_text(it, &format!("DONE {count}")))
    }
}

/// The values of a question, all of them as text.
fn read_values(body: &[u8]) -> Option<Values> {
    // Two empty names and no word about how the values are written.
    let (count, mut rest) = body.get(4..)?.split_first_chunk::<2>()?;
    let mut values = Values::new();
    for _ in 0..u16::from_be_bytes(*count) {
        let (length, after) = rest.split_first_chunk::<4>()?;
        rest = after;
        values.push(match usize::try_from(i32::from_be_bytes(*length)) {
            Ok(length) => {
                let (value, after) = rest.split_at_checked(length)?;
                rest = after;
                Some(String::from_utf8_lossy(value).into_owned())
            }
            Err(_) => None,
        });
    }
    Some(values)
}

/// Reads "{…}" with its texts and numbers.
fn read_list(list: &str) -> Values {
    let mut items = Values::new();
    let mut letters = list.trim_start_matches('{').chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '"' => {
                let mut item = String::new();
                while let Some(letter) = letters.next().filter(|letter| *letter != '"') {
                    item.extend(if letter == '\\' { letters.next() } else { Some(letter) });
                }
                items.push(Some(item));
            }
            ',' | '}' => {}
            first => {
                let mut item = String::from(first);
                while let Some(letter) = letters.next_if(|letter| !",}".contains(*letter)) {
                    item.push(letter);
                }
                items.push((item != "NULL").then_some(item));
            }
        }
    }
    items
}

impl Memory {
    fn answer(
        &mut self,
        question: &str,
        values: &[Option<String>],
    ) -> Result<(Vec<Values>, usize), Refused> {
        if let Some(refused) = &self.refusal {
            return Err(refused.clone());
        }
        if let Some(odd) = &self.odd
            && values.iter().flatten().any(|value| value.contains(odd))
        {
            return Err(("22021".into(), "invalid byte sequence".into()));
        }
        let is_closed =
            matches!(question, READ_NOTES | READ_ACTIONS | FORGET_NOTES | FORGET_ACTIONS)
                && self.only_writes;
        if is_closed {
            return Err(("42501".into(), "permission denied for table".into()));
        }
        let text = |index: usize| values.get(index).cloned().flatten().unwrap_or_default();
        let number = |text: &str| text.parse::<i64>().unwrap_or_default();
        let found = |rows: Vec<Values>| {
            let count = rows.len();
            Ok((rows, count))
        };
        // Turns lists, one for each column, into rows.
        let rows = |columns: std::ops::Range<usize>| -> Vec<Values> {
            let lists: Vec<Values> = columns.map(|index| read_list(&text(index))).collect();
            let count = lists.first().map_or(0, Vec::len);
            (0..count)
                .map(|row| lists.iter().map(|list| list.get(row).cloned().flatten()).collect())
                .collect()
        };
        let part = |row: &Values, index: usize| row[index].clone().unwrap_or_default();
        match question {
            MISSING => {
                let missing = if self.has_tables { "0" } else { "3" };
                found(vec![vec![Some(missing.into())]])
            }
            RIGHTS => {
                let right = |is_given: bool| Some(if is_given { "t" } else { "f" }.to_owned());
                let more = right(!self.only_writes);
                found(vec![vec![right(true), more.clone(), more]])
            }
            TELL_PCS => {
                let rows = rows(0..4);
                let count = rows.len();
                self.pcs.extend(rows.into_iter().map(|row| (part(&row, 0), row)));
                Ok((Vec::new(), count))
            }
            READ_PCS => found(self.pcs.values().cloned().collect()),
            ADD_NOTES => {
                let before = self.notes.len();
                for row in rows(0..16) {
                    let place = (number(&part(&row, 1)), part(&row, 0), number(&part(&row, 2)));
                    self.notes.entry(place).or_insert(row);
                }
                Ok((Vec::new(), self.notes.len() - before))
            }
            READ_NOTES => {
                let [first, end, start] = [0, 1, 2].map(|index| number(&text(index)));
                let notes = self.notes.iter().filter(|((began, ..), row)| {
                    (first..end).contains(began) && number(&part(row, 3)) >= start
                });
                // Without the number, which nobody asks for.
                let without = |row: &Values| {
                    let mut row = row.clone();
                    row.remove(2);
                    row
                };
                found(notes.map(|(_, row)| without(row)).collect())
            }
            FORGET_NOTES => {
                let (pcs, before) = (read_list(&text(0)), number(&text(1)));
                let count = self.notes.len();
                self.notes.retain(|(began, pc, _), _| {
                    *began >= before || !pcs.iter().flatten().any(|other| other == pc)
                });
                Ok((Vec::new(), count - self.notes.len()))
            }
            ADD_ACTIONS => {
                let before = self.actions.len();
                for mut row in rows(1..8) {
                    let place = (number(&part(&row, 0)), number(&part(&row, 1)), text(0));
                    let rest = row.split_off(2);
                    self.actions.entry(place).or_insert(rest);
                }
                Ok((Vec::new(), self.actions.len() - before))
            }
            READ_ACTIONS => {
                let [start, end, most] = [0, 1, 2].map(|index| number(&text(index)));
                let actions = self.actions.iter().rev();
                let actions = actions.filter(|((at, ..), _)| (start..end).contains(at));
                let row = |((at, number, _), rest): (&(i64, i64, String), &Values)| {
                    let mut row = vec![Some(at.to_string()), Some(number.to_string())];
                    row.extend(rest.iter().cloned());
                    row
                };
                found(actions.take(usize::try_from(most).unwrap_or(0)).map(row).collect())
            }
            FORGET_ACTIONS => {
                let count = self.actions.len();
                self.actions
                    .retain(|(at, _, console), _| *console != text(0) || *at >= number(&text(1)));
                Ok((Vec::new(), count - self.actions.len()))
            }
            _ => Err(("42601".into(), "this database only knows the shared history".into())),
        }
    }
}
