//! A made-up server on this PC, for tests and for the practice class. It keeps what it is
//! sent in memory, and understands just enough of each kind of storage.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use crate::{
    Secret,
    s3::Signer,
    words::{element, sha256},
};

/// One request that came in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Heard {
    pub method: String,
    /// With everything behind the question mark.
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Heard {
    pub fn header(&self, name: &str) -> Option<&str> {
        let found = self.headers.iter().find(|(other, _)| other.eq_ignore_ascii_case(name));
        found.map(|(_, value)| value.as_str())
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn query(&self, name: &str) -> Option<&str> {
        let (_, query) = self.path.split_once('?')?;
        let mut parts = query.split('&').map(|part| part.split_once('=').unwrap_or((part, "")));
        parts.find(|(other, _)| *other == name).map(|(_, value)| value)
    }
}

#[derive(Default)]
struct Memory {
    heard: Vec<Heard>,
    /// By path, as it was written in the address.
    files: BTreeMap<String, Vec<u8>>,
    folders: BTreeSet<String>,
    /// Parts of files, by the name of the whole and of the part.
    parts: BTreeMap<(String, String), Vec<u8>>,
    /// The status that everything is answered with, and how often.
    refusal: Option<(u16, usize)>,
    /// Who may sign, with which secret.
    signer: Option<Signer>,
}

/// Runs until it is dropped.
pub struct PretendServer {
    address: SocketAddr,
    memory: Arc<Mutex<Memory>>,
    is_over: Arc<AtomicBool>,
}

fn lock(memory: &Mutex<Memory>) -> MutexGuard<'_, Memory> {
    memory.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PretendServer {
    /// # Panics
    /// If this PC has no port left.
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this PC");
        let address = listener.local_addr().expect("the port that was just opened");
        let (memory, is_over) = (Arc::<Mutex<Memory>>::default(), Arc::<AtomicBool>::default());
        let (theirs, end) = (Arc::clone(&memory), Arc::clone(&is_over));
        thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                if end.load(Ordering::Relaxed) {
                    return;
                }
                let (memory, end) = (Arc::clone(&theirs), Arc::clone(&end));
                thread::spawn(move || serve(&stream, &memory, &end));
            }
        });
        Self { address, memory, is_over }
    }

    pub fn address(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    /// Everything that came in, the oldest first.
    pub fn heard(&self) -> Vec<Heard> {
        lock(&self.memory).heard.clone()
    }

    /// The paths of all files, as they were written in the address.
    pub fn names(&self) -> Vec<String> {
        lock(&self.memory).files.keys().cloned().collect()
    }

    pub fn file(&self, path: &str) -> Option<Vec<u8>> {
        lock(&self.memory).files.get(path).cloned()
    }

    /// Parts that nobody has joined or thrown away yet.
    pub fn loose_parts(&self) -> usize {
        lock(&self.memory).parts.len()
    }

    /// Answers everything with this status from now on.
    pub fn refuse(&self, status: u16) {
        lock(&self.memory).refusal = Some((status, usize::MAX));
    }

    /// Answers this many requests with this status, and the others as usual.
    pub fn refuse_times(&self, status: u16, times: usize) {
        lock(&self.memory).refusal = Some((status, times));
    }

    pub fn accept(&self) {
        lock(&self.memory).refusal = None;
    }

    /// Takes only requests that are signed with this secret.
    pub fn check_signatures(&self, key: &str, secret: &Secret, region: &str) {
        let (key, region) = (key.to_owned(), region.to_owned());
        lock(&self.memory).signer = Some(Signer { key, secret: secret.clone(), region });
    }
}

impl Drop for PretendServer {
    fn drop(&mut self) {
        self.is_over.store(true, Ordering::Relaxed);
        // It wakes up only when somebody comes.
        let _ = TcpStream::connect(self.address);
    }
}

fn serve(stream: &TcpStream, memory: &Mutex<Memory>, is_over: &AtomicBool) {
    let mut reader = BufReader::new(stream);
    while let Some(heard) = listen(&mut reader) {
        // A server that is gone doesn't answer on old connections either.
        if is_over.load(Ordering::Relaxed) {
            return;
        }
        let (status, headers, body) = lock(memory).answer(heard);
        let length = body.len();
        let answer =
            format!("HTTP/1.1 {status} -\r\n{headers}Content-Length: {length}\r\n\r\n{body}");
        let mut stream = stream;
        if stream.write_all(answer.as_bytes()).is_err() {
            return;
        }
    }
}

fn listen(reader: &mut impl BufRead) -> Option<Heard> {
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut words = line.split_whitespace().map(str::to_owned);
    let mut heard = Heard { method: words.next()?, path: words.next()?, ..Heard::default() };
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        match line.trim_end().split_once(": ") {
            Some((name, value)) => heard.headers.push((name.to_owned(), value.to_owned())),
            None if line.trim_end().is_empty() => break,
            None => return None,
        }
    }
    let length = heard.header("Content-Length").and_then(|length| length.parse().ok());
    reader.take(length.unwrap_or(0)).read_to_end(&mut heard.body).ok()?;
    Some(heard)
}

/// A status, more lines for the head, and the body.
type Reply = (u16, String, String);

fn just(status: u16) -> Reply {
    (status, String::new(), String::new())
}

fn error(status: u16, message: &str) -> Reply {
    (status, String::new(), format!("<Error><Message>{message}</Message></Error>"))
}

impl Memory {
    fn answer(&mut self, heard: Heard) -> Reply {
        self.heard.push(heard.clone());
        if let Some((status, times)) = &mut self.refusal
            && *times > 0
        {
            *times -= 1;
            return error(*status, "Not today.");
        }
        if let Some(signer) = &self.signer
            && !is_signed(&heard, signer)
        {
            return error(403, "The signature does not match.");
        }
        let path = heard.path.split('?').next().unwrap_or_default().to_owned();
        let is_in_parts = heard.query("uploadId").is_some() || heard.query("uploads").is_some();
        match heard.method.as_str() {
            "PUT" if heard.query("comp") == Some("blocklist") => self.join(path, &heard, "Latest"),
            "PUT" if heard.query("partNumber").is_some() || heard.query("blockid").is_some() => {
                let part = heard.query("partNumber").or(heard.query("blockid"));
                let part = part.unwrap_or_default().replace("%3D", "=");
                let tag = tag_of(&heard.body);
                self.parts.insert((path, part), heard.body);
                (201, format!("ETag: \"{tag}\"\r\n"), String::new())
            }
            "PUT" => {
                let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
                let is_dav =
                    heard.header("Authorization").is_some_and(|it| it.starts_with("Basic"));
                if is_dav && !self.has_folder(folder) {
                    return error(409, "There is no such folder.");
                }
                self.files.insert(path, heard.body);
                just(201)
            }
            "POST" if heard.query("uploads").is_some() => {
                (200, String::new(), "<Result><UploadId>up/1+2</UploadId></Result>".into())
            }
            "POST" if is_in_parts => self.join(path, &heard, "PartNumber"),
            "POST" => just(204),
            "DELETE" if is_in_parts => {
                self.parts.retain(|(whole, _), _| *whole != path);
                just(204)
            }
            "DELETE" => just(if self.files.remove(&path).is_some() { 204 } else { 404 }),
            "MKCOL" => {
                let path = path.trim_end_matches('/').to_owned();
                let above = path.rsplit_once('/').map_or("", |(above, _)| above);
                match self.has_folder(above) {
                    false => error(409, "There is no folder for it."),
                    true if self.folders.insert(path) => just(201),
                    true => just(405),
                }
            }
            _ => just(405),
        }
    }

    /// The first folder is always there.
    fn has_folder(&self, path: &str) -> bool {
        path.matches('/').count() <= 1 || self.folders.contains(path)
    }

    fn join(&mut self, path: String, heard: &Heard, name: &str) -> Reply {
        let list = heard.text();
        let mut whole = Vec::new();
        for item in list.split(&format!("<{name}>")).skip(1) {
            let part = item.split('<').next().unwrap_or_default().to_owned();
            let Some(bytes) = self.parts.remove(&(path.clone(), part)) else {
                return error(400, "A part is missing.");
            };
            let tag = element(item, "ETag").map(|tag| tag.trim_matches('"').to_owned());
            if tag.is_some_and(|tag| tag != tag_of(&bytes)) {
                // Real servers also say this after they have begun with a good status.
                return error(200, "A part has another tag.");
            }
            whole.extend(bytes);
        }
        self.files.insert(path, whole);
        just(201)
    }
}

fn tag_of(bytes: &[u8]) -> String {
    data_encoding::HEXLOWER.encode(&sha256(bytes)[..8])
}

/// Signs what has arrived once more, to see whether anything is different.
fn is_signed(heard: &Heard, signer: &Signer) -> bool {
    let header = |name| heard.header(name).unwrap_or_default();
    let (path, query) = heard.path.split_once('?').unwrap_or((&heard.path, ""));
    let sum = data_encoding::HEXLOWER.encode(&sha256(&heard.body));
    let moment = header("x-amz-date");
    let signed = [("host", header("host")), ("x-amz-content-sha256", &sum), ("x-amz-date", moment)];
    let expected = signer.sign((&heard.method, path, query), &signed, (&sum, moment));
    header("Authorization") == expected
}
