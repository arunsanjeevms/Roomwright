//! Talks to a PostgreSQL server, as much as a shared history needs.
//!
//! Between two PCs everything is encrypted, and the server's certificate has to be one
//! that this PC trusts or that somebody has confirmed. The password never leaves this PC.

use std::{
    fmt::Write as _,
    io::{self, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    time::Duration,
};

use data_encoding::HEXUPPER;
use rw_win::tls::{Tls, TlsError};
use serde::{Deserialize, Serialize};

use crate::{
    Problem, Secret,
    scram::Scram,
    sftp::host_and_port,
    words::{sha256, short},
};

const USUAL_PORT: u16 = 5432;
/// Version 3.0, which every server since 2003 speaks.
pub(crate) const VERSION: u32 = 3 << 16;
/// Asks for encryption, in place of a version.
pub(crate) const ENCRYPT: u32 = 80_877_103;
const PATIENCE: Duration = Duration::from_secs(10);
/// A large report may keep the server busy for a while.
const LONG_PATIENCE: Duration = Duration::from_secs(90);
/// No single message of ours or theirs is longer than this.
const LONGEST: usize = 64 << 20;

/// Which database, and who asks. The password isn't here.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseSettings {
    /// "db.school.example" or "db.school.example:5433".
    pub address: String,
    pub database: String,
    pub user: String,
    /// The fingerprint of the certificate that somebody has confirmed, or nothing.
    pub certificate: String,
}

impl DatabaseSettings {
    /// Takes away spaces that came along with copying.
    pub fn tidy(&mut self) {
        for text in [&mut self.address, &mut self.database, &mut self.user] {
            *text = text.trim().to_owned();
        }
    }

    pub fn check(&self) -> Result<(), Problem> {
        host_and_port(&self.address, USUAL_PORT)?;
        let is_odd = |text: &str| text.contains('\0');
        match () {
            () if self.database.is_empty() || is_odd(&self.database) => Err(Problem::NoDatabase),
            () if self.user.is_empty() || is_odd(&self.user) => Err(Problem::NoUser),
            () => Ok(()),
        }
    }

    /// What a password is for, so that it never goes to another server.
    pub fn purpose(&self) -> String {
        format!("postgresql {} at {}", self.user, self.address)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DatabaseError {
    #[error(transparent)]
    Settings(#[from] Problem),
    #[error("no server with that name was found")]
    NotFound,
    #[error("the server can't be reached")]
    Unreachable,
    #[error("the server took too long to answer")]
    TimedOut,
    #[error("the connection broke off")]
    BrokeOff,
    #[error("{reason}")]
    UnknownCertificate { fingerprint: String, reason: String },
    #[error("the server doesn't encrypt connections, so anyone on the way could read along")]
    NotEncrypted,
    #[error(
        "the server wants the password in a way that isn't safe. Whoever looks after it can \
         switch it to \"scram-sha-256\""
    )]
    OldPassword,
    #[error("the server couldn't prove that it knows the password")]
    NotProven,
    #[error("the answer isn't one of a PostgreSQL server")]
    NotUnderstood,
    #[error(
        "the tables for the history aren't there yet, and this account isn't allowed to make \
         them"
    )]
    NoTables,
    #[error("this PC and the server can't agree on an encryption: {0}")]
    Encryption(String),
    #[error("{}", explain(code, words))]
    Refused { code: String, words: String },
}

fn explain(code: &str, words: &str) -> String {
    match code {
        "28P01" => "the user name or the password is wrong".into(),
        "28000" | "42501" if words.is_empty() => "the server doesn't allow that".into(),
        "28000" => format!("the server doesn't let this account in from here ({words})"),
        "3D000" => "the server has no database with this name".into(),
        "42501" => format!("the account isn't allowed to do that ({words})"),
        "53300" => "the server has too many connections right now".into(),
        "57P03" => "the server is just starting or stopping".into(),
        "53100" => "the server's drive is full".into(),
        _ => format!("{} ({code})", words.trim_end_matches('.')),
    }
}

impl DatabaseError {
    /// Whether only something in what was sent is the problem, and the rest may arrive.
    pub fn is_about_the_data(&self) -> bool {
        // "Data exception", "integrity constraint violation" and "program limit exceeded".
        let is_odd = |code: &str| ["22", "23", "54"].iter().any(|class| code.starts_with(class));
        matches!(self, Self::Refused { code, .. } if is_odd(code))
    }

    pub(crate) fn is(&self, wanted: &str) -> bool {
        matches!(self, Self::Refused { code, .. } if code == wanted)
    }
}

impl From<io::Error> for DatabaseError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            // Windows says "would block" when time is up.
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Self::TimedOut,
            io::ErrorKind::InvalidData => Self::NotUnderstood,
            _ => Self::BrokeOff,
        }
    }
}

/// How a certificate is told apart, the way "openssl x509 -fingerprint -sha256" writes it.
fn fingerprint(certificate: &[u8]) -> String {
    let hex = HEXUPPER.encode(&sha256(certificate));
    let pairs: Vec<&str> =
        hex.as_bytes().chunks(2).filter_map(|it| str::from_utf8(it).ok()).collect();
    pairs.join(":")
}

enum Line {
    Plain(TcpStream),
    Encrypted(Box<Tls<TcpStream>>),
}

impl Read for Line {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(stream) => stream.read(into),
            Self::Encrypted(stream) => stream.read(into),
        }
    }
}

impl Write for Line {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(stream) => stream.write(data),
            Self::Encrypted(stream) => stream.write(data),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(stream) => stream.flush(),
            Self::Encrypted(stream) => stream.flush(),
        }
    }
}

/// Puts messages together. Each one says its length, which counts itself.
#[derive(Default)]
pub(crate) struct Messages(pub(crate) Vec<u8>);

impl Messages {
    pub(crate) fn add(&mut self, kind: Option<u8>, write: impl FnOnce(&mut Vec<u8>)) {
        self.0.extend(kind);
        let start = self.0.len();
        self.0.extend([0; 4]);
        write(&mut self.0);
        let length = (self.0.len() - start) as u32;
        self.0[start..start + 4].copy_from_slice(&length.to_be_bytes());
    }
}

/// Text ends with a zero here, so it can't have one in it.
pub(crate) fn put_text(into: &mut Vec<u8>, text: &str) {
    into.extend(text.bytes().filter(|byte| *byte != 0));
    into.push(0);
}

/// A list of texts in one piece, as PostgreSQL reads it.
pub(crate) fn list<T: AsRef<str>>(items: impl IntoIterator<Item = Option<T>>) -> String {
    let mut list = String::from("{");
    for (index, item) in items.into_iter().enumerate() {
        if index > 0 {
            list.push(',');
        }
        let Some(item) = item else {
            list.push_str("NULL");
            continue;
        };
        list.push('"');
        for letter in item.as_ref().chars() {
            match letter {
                '\0' => continue,
                '"' | '\\' => list.push('\\'),
                _ => {}
            }
            list.push(letter);
        }
        list.push('"');
    }
    list.push('}');
    list
}

/// The same for numbers.
pub(crate) fn numbers(items: impl IntoIterator<Item = Option<i64>>) -> String {
    let mut list = String::from("{");
    for (index, item) in items.into_iter().enumerate() {
        if index > 0 {
            list.push(',');
        }
        let _ = match item {
            Some(item) => write!(list, "{item}"),
            None => write!(list, "NULL"),
        };
    }
    list.push('}');
    list
}

/// One row of an answer. Whatever is empty in the database is `None`.
pub(crate) type Row<'a> = [Option<&'a str>];

/// A connection. After an error that isn't [`DatabaseError::Refused`], it is of no use.
pub(crate) struct Database {
    line: BufReader<Line>,
    is_signed_in: bool,
}

impl Database {
    pub(crate) fn connect(
        settings: &DatabaseSettings,
        password: &Secret,
    ) -> Result<Self, DatabaseError> {
        settings.check()?;
        let (host, port) = host_and_port(&settings.address, USUAL_PORT)?;
        let places: Vec<_> =
            (host.as_str(), port).to_socket_addrs().map_err(|_| DatabaseError::NotFound)?.collect();
        let mut stream = places
            .iter()
            .find_map(|place| TcpStream::connect_timeout(place, PATIENCE).ok())
            .ok_or(DatabaseError::Unreachable)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(LONG_PATIENCE))?;

        let mut greeting = Messages::default();
        greeting.add(None, |it| it.extend(ENCRYPT.to_be_bytes()));
        stream.write_all(&greeting.0)?;
        // One letter, and nothing after it: more would have come from somebody else.
        let mut answer = [0];
        stream.read_exact(&mut answer)?;
        let line = match answer[0] {
            b'S' => {
                let is_known = |it: &[u8]| fingerprint(it) == settings.certificate;
                Line::Encrypted(Box::new(Tls::start(stream, &host, is_known).map_err(untrusted)?))
            }
            // Nobody else can listen on the way from this PC to itself.
            b'N' if stream.peer_addr().is_ok_and(|it| it.ip().to_canonical().is_loopback()) => {
                Line::Plain(stream)
            }
            b'N' => return Err(DatabaseError::NotEncrypted),
            _ => return Err(DatabaseError::NotUnderstood),
        };
        let line = BufReader::with_capacity(64 * 1024, line);
        let mut database = Self { line, is_signed_in: false };
        database.sign_in(settings, password)?;
        database.is_signed_in = true;
        if let Line::Plain(stream) = database.line.get_ref() {
            stream.set_read_timeout(Some(LONG_PATIENCE))?;
        }
        if let Line::Encrypted(tls) = database.line.get_ref() {
            tls.stream().set_read_timeout(Some(LONG_PATIENCE))?;
        }
        Ok(database)
    }

    fn send(&mut self, messages: &Messages) -> Result<(), DatabaseError> {
        if messages.0.len() > LONGEST {
            return Err(DatabaseError::BrokeOff);
        }
        let line = self.line.get_mut();
        line.write_all(&messages.0)?;
        Ok(line.flush()?)
    }

    /// Reads one message: what kind it is, and what it says.
    fn hear(&mut self) -> Result<(u8, Vec<u8>), DatabaseError> {
        let mut head = [0; 5];
        self.line.read_exact(&mut head)?;
        let length = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
        let length = length.checked_sub(4).filter(|length| *length <= LONGEST);
        let mut body = vec![0; length.ok_or(DatabaseError::NotUnderstood)?];
        self.line.read_exact(&mut body)?;
        Ok((head[0], body))
    }

    fn sign_in(
        &mut self,
        settings: &DatabaseSettings,
        password: &Secret,
    ) -> Result<(), DatabaseError> {
        let mut greeting = Messages::default();
        greeting.add(None, |it| {
            it.extend(VERSION.to_be_bytes());
            for (name, value) in [
                ("user", settings.user.as_str()),
                ("database", &settings.database),
                ("application_name", "Roomwright"),
                ("client_encoding", "UTF8"),
            ] {
                put_text(it, name);
                put_text(it, value);
            }
            it.push(0);
        });
        self.send(&greeting)?;

        let mut scram = None;
        let mut expected = None;
        let mut is_proven = true;
        loop {
            let (kind, body) = self.hear()?;
            match (kind, &body[..]) {
                (b'R', [0, 0, 0, 0]) if is_proven => {}
                (b'R', [0, 0, 0, 0]) => return Err(DatabaseError::NotProven),
                // It asks for the password itself, or for one that is mixed badly.
                (b'R', [0, 0, 0, 3] | [0, 0, 0, 5, ..]) => return Err(DatabaseError::OldPassword),
                (b'R', [0, 0, 0, 10, kinds @ ..]) => {
                    let knows =
                        kinds.split(|byte| *byte == 0).any(|it| it == Scram::NAME.as_bytes());
                    if !knows {
                        return Err(DatabaseError::OldPassword);
                    }
                    is_proven = false;
                    let ours = Scram::new(password).map_err(|_| DatabaseError::BrokeOff)?;
                    let first = ours.first();
                    scram = Some(ours);
                    let mut answer = Messages::default();
                    answer.add(Some(b'p'), |it| {
                        put_text(it, Scram::NAME);
                        it.extend((first.len() as u32).to_be_bytes());
                        it.extend(first.bytes());
                    });
                    self.send(&answer)?;
                }
                (b'R', [0, 0, 0, 11, question @ ..]) => {
                    let question =
                        str::from_utf8(question).map_err(|_| DatabaseError::NotUnderstood)?;
                    let (answer, theirs) = scram
                        .take()
                        .and_then(|scram| scram.answer(question))
                        .ok_or(DatabaseError::NotUnderstood)?;
                    expected = Some(theirs);
                    let mut message = Messages::default();
                    message.add(Some(b'p'), |it| it.extend(answer.bytes()));
                    self.send(&message)?;
                }
                (b'R', [0, 0, 0, 12, last @ ..]) => {
                    let last = str::from_utf8(last).unwrap_or_default();
                    is_proven = expected.take().is_some_and(|theirs| theirs.is_proven(last));
                    if !is_proven {
                        return Err(DatabaseError::NotProven);
                    }
                }
                (b'R', _) => return Err(DatabaseError::OldPassword),
                (b'E', _) => return Err(refusal(&body)),
                (b'Z', _) if is_proven => return Ok(()),
                // Settings, a number for stopping questions, and notes.
                (b'S' | b'K' | b'N' | b'v', _) => {}
                _ => return Err(DatabaseError::NotUnderstood),
            }
        }
    }

    /// Asks one question. The values stand for `$1`, `$2` and so on. Returns how many
    /// rows were changed or found.
    pub(crate) fn ask(
        &mut self,
        question: &str,
        values: &[Option<&str>],
        each: impl FnMut(&Row<'_>),
    ) -> Result<u64, DatabaseError> {
        let mut messages = Messages::default();
        messages.add(Some(b'P'), |it| {
            put_text(it, "");
            put_text(it, question);
            it.extend([0; 2]);
        });
        messages.add(Some(b'B'), |it| {
            it.extend([0; 4]);
            it.extend((values.len() as u16).to_be_bytes());
            for value in values {
                let Some(value) = value else {
                    it.extend((-1_i32).to_be_bytes());
                    continue;
                };
                it.extend((value.len() as u32).to_be_bytes());
                it.extend(value.bytes());
            }
            it.extend([0; 2]);
        });
        messages.add(Some(b'E'), |it| it.extend([0; 5]));
        messages.add(Some(b'S'), |_| {});
        self.send(&messages)?;
        self.answers(each)
    }

    /// Does several things that belong together: all of them, or none.
    pub(crate) fn run(&mut self, script: &str) -> Result<(), DatabaseError> {
        let mut messages = Messages::default();
        messages.add(Some(b'Q'), |it| put_text(it, script));
        self.send(&messages)?;
        self.answers(|_| {}).map(drop)
    }

    fn answers(&mut self, mut each: impl FnMut(&Row<'_>)) -> Result<u64, DatabaseError> {
        let mut result = Ok(0);
        loop {
            let (kind, body) = self.hear()?;
            match kind {
                b'D' => each(&row(&body).ok_or(DatabaseError::NotUnderstood)?),
                b'C' => {
                    // "INSERT 0 12", or "SELECT 3".
                    let words = String::from_utf8_lossy(&body);
                    let last = words.trim_end_matches('\0').rsplit(' ').next();
                    let count = last.and_then(|last| last.parse().ok()).unwrap_or(0);
                    result = result.map(|_| count);
                }
                // It is still followed by the sign that the next question may come.
                b'E' => result = Err(refusal(&body)),
                b'Z' => return result,
                b'1' | b'2' | b'3' | b'n' | b's' | b't' | b'T' | b'I' | b'S' | b'N' | b'A' => {}
                _ => return Err(DatabaseError::NotUnderstood),
            }
        }
    }
}

impl Drop for Database {
    /// Says goodbye, so that nobody finds a broken connection in the server's log.
    fn drop(&mut self) {
        if !self.is_signed_in {
            return;
        }
        let mut goodbye = Messages::default();
        goodbye.add(Some(b'X'), |_| {});
        let _ = self.send(&goodbye);
    }
}

fn untrusted(error: TlsError) -> DatabaseError {
    match error {
        TlsError::NotTrusted { certificate, reason } => DatabaseError::UnknownCertificate {
            fingerprint: fingerprint(&certificate),
            reason: reason.to_string(),
        },
        TlsError::Connection(error) => error.into(),
        error @ (TlsError::NoAgreement(_) | TlsError::Windows(_)) => {
            DatabaseError::Encryption(error.to_string())
        }
    }
}

fn row(body: &[u8]) -> Option<Vec<Option<&str>>> {
    let (count, mut rest) = body.split_first_chunk::<2>()?;
    let mut row = Vec::with_capacity(usize::from(u16::from_be_bytes(*count)));
    for _ in 0..u16::from_be_bytes(*count) {
        let (length, after) = rest.split_first_chunk::<4>()?;
        let Ok(length) = usize::try_from(i32::from_be_bytes(*length)) else {
            row.push(None);
            rest = after;
            continue;
        };
        let (value, after) = after.split_at_checked(length)?;
        row.push(Some(str::from_utf8(value).ok()?));
        rest = after;
    }
    Some(row)
}

/// What the server says about a problem: parts that each begin with a letter.
fn refusal(body: &[u8]) -> DatabaseError {
    let mut code = String::new();
    let mut words = String::new();
    for part in body.split(|byte| *byte == 0) {
        let Some((kind, text)) = part.split_first() else { continue };
        let text = String::from_utf8_lossy(text);
        match kind {
            b'C' => code = short(&text),
            b'M' => words = short(&text),
            _ => {}
        }
    }
    DatabaseError::Refused { code, words }
}

#[cfg(test)]
mod tests {
    use std::{net::TcpListener, thread};

    use super::*;

    fn settings(address: &str) -> DatabaseSettings {
        DatabaseSettings {
            address: address.into(),
            database: "school".into(),
            user: "roomwright".into(),
            certificate: String::new(),
        }
    }

    /// What happens if a server on this PC does this.
    fn against(server: impl FnOnce(TcpStream) + Send + 'static) -> DatabaseError {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let settings = settings(&listener.local_addr().unwrap().to_string());
        let server = thread::spawn(move || server(listener.accept().unwrap().0));
        let error = Database::connect(&settings, &Secret::new("blue whale")).err().unwrap();
        server.join().unwrap();
        error
    }

    /// Reads one message without a kind, such as a greeting.
    fn greeting(stream: &mut TcpStream) -> Vec<u8> {
        let mut length = [0; 4];
        stream.read_exact(&mut length).unwrap();
        let mut body = vec![0; u32::from_be_bytes(length) as usize - 4];
        stream.read_exact(&mut body).unwrap();
        body
    }

    #[test]
    fn a_server_that_lies_gets_nothing() {
        // It takes any password without having proven that it knows it.
        let error = against(|mut stream| {
            assert_eq!(greeting(&mut stream), ENCRYPT.to_be_bytes());
            stream.write_all(b"N").unwrap();
            let hello = String::from_utf8_lossy(&greeting(&mut stream)).into_owned();
            assert!(hello.contains("user\0roomwright\0database\0school\0"), "{hello}");
            stream.write_all(b"R\0\0\0\x17\0\0\0\x0aSCRAM-SHA-256\0\0").unwrap();
            let mut first = [0; 200];
            let count = stream.read(&mut first).unwrap();
            assert!(!String::from_utf8_lossy(&first[..count]).contains("whale"));
            stream.write_all(b"R\0\0\0\x08\0\0\0\0Z\0\0\0\x05I").unwrap();
        });
        assert!(matches!(error, DatabaseError::NotProven), "{error}");
        // It wants to read the password itself.
        let error = against(|mut stream| {
            greeting(&mut stream);
            stream.write_all(b"N").unwrap();
            greeting(&mut stream);
            stream.write_all(b"R\0\0\0\x08\0\0\0\x03").unwrap();
            assert_eq!(stream.read(&mut [0; 9]).unwrap_or(0), 0);
        });
        assert!(matches!(error, DatabaseError::OldPassword), "{error}");
    }

    #[test]
    fn whatever_isnt_a_database_is_told_as_such() {
        let error = against(|mut stream| {
            greeting(&mut stream);
            stream.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").unwrap();
        });
        assert!(matches!(error, DatabaseError::NotUnderstood), "{error}");
        let error = against(|mut stream| drop(greeting(&mut stream)));
        assert!(matches!(error, DatabaseError::BrokeOff), "{error}");
        // A message that would fill the memory.
        let error = against(|mut stream| {
            greeting(&mut stream);
            stream.write_all(b"N").unwrap();
            greeting(&mut stream);
            stream.write_all(b"R\xff\xff\xff\xff").unwrap();
        });
        assert!(matches!(error, DatabaseError::NotUnderstood), "{error}");
        let nobody = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let error = Database::connect(&settings(&nobody.to_string()), &Secret::new("x"));
        assert!(matches!(error.err(), Some(DatabaseError::Unreachable)));
    }

    #[test]
    fn what_is_missing_is_told() {
        let problem = |change: fn(&mut DatabaseSettings)| {
            let mut settings = settings(" db.school.example:5433 ");
            change(&mut settings);
            settings.tidy();
            settings.check().err()
        };
        assert_eq!(problem(|_| {}), None);
        assert_eq!(problem(|it| it.address = "".into()), Some(Problem::NoAddress));
        assert_eq!(problem(|it| it.database = " ".into()), Some(Problem::NoDatabase));
        assert_eq!(problem(|it| it.user = "".into()), Some(Problem::NoUser));
        let address = Some(Problem::BadAddress("https://db.example".into()));
        assert_eq!(problem(|it| it.address = "https://db.example".into()), address);
    }

    #[test]
    fn lists_hold_any_text() {
        let odd = [Some("a\"b\\c"), None, Some(""), Some("NULL"), Some("{x, y}\0")];
        assert_eq!(list(odd), r#"{"a\"b\\c",NULL,"","NULL","{x, y}"}"#);
        assert_eq!(list::<&str>([]), "{}");
        assert_eq!(numbers([Some(1), None, Some(-2)]), "{1,NULL,-2}");
    }

    #[test]
    fn a_certificate_is_told_apart_like_in_openssl() {
        let print = fingerprint(b"abc");
        assert!(print.starts_with("BA:78:16:BF:8F:01:CF:EA:"), "{print}");
        assert_eq!(print.len(), 95);
    }
}
