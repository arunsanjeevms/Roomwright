//! A made-up SSH server on this PC that takes files over SFTP and keeps them in memory.
//!
//! It knows exactly one way of exchanging keys, one kind of server key and one cipher, all
//! of which every current OpenSSH has as well. It's only good for tests.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Mutex, MutexGuard},
    thread,
};

use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use curve25519_dalek::{
    EdwardsPoint, MontgomeryPoint, Scalar, edwards::CompressedEdwardsY, scalar::clamp_integer,
};
use data_encoding::BASE64;
use sha2::{Digest, Sha256, Sha512};

const OURS: &str = "SSH-2.0-Roomwright_test";

/// Who may come in.
#[derive(Clone, Default)]
pub struct Door {
    pub user: String,
    pub password: Option<String>,
    /// As it stands in the file that ends with ".pub", without the comment.
    pub key: Option<String>,
}

#[derive(Default)]
pub struct Disk {
    /// By their whole path.
    pub files: BTreeMap<String, Vec<u8>>,
    pub folders: BTreeSet<String>,
    /// How many people have shown a password or key.
    pub tries: usize,
}

pub struct SshServer {
    pub address: SocketAddr,
    /// "ssh-ed25519 AAAA…"
    pub key: String,
    disk: Arc<Mutex<Disk>>,
}

impl SshServer {
    pub fn start(door: Door) -> Self {
        let mut seed = [0; 32];
        getrandom::fill(&mut seed).unwrap();
        let signer = Arc::new(Signer::new(&seed));
        let key = format!("ssh-ed25519 {}", BASE64.encode(&signer.blob()));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let disk = Arc::<Mutex<Disk>>::default();
        lock(&disk).folders.insert("/home".into());
        let theirs = Arc::clone(&disk);
        thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                let (door, signer, disk) = (door.clone(), Arc::clone(&signer), Arc::clone(&theirs));
                // Whoever only looks at the key hangs up in the middle.
                thread::spawn(move || serve(stream, &door, &signer, &disk));
            }
        });
        Self { address, key, disk }
    }

    pub fn disk(&self) -> MutexGuard<'_, Disk> {
        lock(&self.disk)
    }
}

fn lock(disk: &Mutex<Disk>) -> MutexGuard<'_, Disk> {
    disk.lock().unwrap()
}

/// An Ed25519 key.
struct Signer {
    scalar: Scalar,
    prefix: [u8; 32],
    public: [u8; 32],
}

fn sha512(parts: &[&[u8]]) -> [u8; 64] {
    let mut hash = Sha512::new();
    parts.iter().for_each(|part| hash.update(part));
    hash.finalize().into()
}

impl Signer {
    fn new(seed: &[u8; 32]) -> Self {
        let hash = sha512(&[seed]);
        let scalar = Scalar::from_bytes_mod_order(clamp_integer(hash[..32].try_into().unwrap()));
        let public = EdwardsPoint::mul_base(&scalar).compress().to_bytes();
        Self { scalar, prefix: hash[32..].try_into().unwrap(), public }
    }

    fn blob(&self) -> Vec<u8> {
        [text(b"ssh-ed25519"), text(&self.public)].concat()
    }

    fn sign(&self, message: &[u8]) -> Vec<u8> {
        let r = Scalar::from_bytes_mod_order_wide(&sha512(&[&self.prefix, message]));
        let point = EdwardsPoint::mul_base(&r).compress().to_bytes();
        let k = Scalar::from_bytes_mod_order_wide(&sha512(&[&point, &self.public, message]));
        let signature = [point, (r + k * self.scalar).to_bytes()].concat();
        [text(b"ssh-ed25519"), text(&signature)].concat()
    }
}

/// `public` is what comes after the name of the kind of key.
fn is_signed(public: &[u8; 32], signature: &[u8], message: &[u8]) -> bool {
    let (point, s): ([u8; 32], [u8; 32]) =
        (signature[..32].try_into().unwrap(), signature[32..].try_into().unwrap());
    let k = Scalar::from_bytes_mod_order_wide(&sha512(&[&point, public, message]));
    let Some(key) = CompressedEdwardsY(*public).decompress() else { return false };
    let expected = EdwardsPoint::mul_base(&Scalar::from_bytes_mod_order(s)) - k * key;
    expected.compress().to_bytes() == point
}

/// How SSH writes text: the length first.
fn text(bytes: &[u8]) -> Vec<u8> {
    [&(bytes.len() as u32).to_be_bytes()[..], bytes].concat()
}

/// How it writes large numbers.
fn number(bytes: &[u8]) -> Vec<u8> {
    let start = bytes.iter().position(|byte| *byte != 0).unwrap_or(bytes.len());
    let bytes = &bytes[start..];
    if bytes.first().is_some_and(|first| first & 0x80 != 0) {
        return text(&[&[0], bytes].concat());
    }
    text(bytes)
}

/// Takes one piece after the other from a message.
struct Pieces<'a>(&'a [u8]);

impl<'a> Pieces<'a> {
    fn take(&mut self, count: usize) -> &'a [u8] {
        let (taken, rest) = self.0.split_at(count);
        self.0 = rest;
        taken
    }

    fn byte(&mut self) -> u8 {
        self.take(1)[0]
    }

    fn u32(&mut self) -> u32 {
        u32::from_be_bytes(self.take(4).try_into().unwrap())
    }

    fn u64(&mut self) -> u64 {
        u64::from_be_bytes(self.take(8).try_into().unwrap())
    }

    fn bytes(&mut self) -> &'a [u8] {
        let length = self.u32() as usize;
        self.take(length)
    }

    fn text(&mut self) -> String {
        String::from_utf8(self.bytes().to_vec()).unwrap()
    }
}

/// One direction of an encrypted connection.
struct Cipher {
    cipher: Aes256Gcm,
    nonce: [u8; 12],
}

impl Cipher {
    fn next(&mut self) -> [u8; 12] {
        let now = self.nonce;
        let count = u64::from_be_bytes(now[4..].try_into().unwrap()).wrapping_add(1);
        self.nonce[4..].copy_from_slice(&count.to_be_bytes());
        now
    }
}

struct Wire {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    ciphers: Option<(Cipher, Cipher)>,
}

impl Wire {
    fn send(&mut self, message: &[u8]) -> io::Result<()> {
        let is_open = self.ciphers.is_none();
        // Without encryption, the length counts for the padding too.
        let before = if is_open { 5 } else { 1 };
        let block = if is_open { 8 } else { 16 };
        let mut padding = block - (before + message.len()) % block;
        if padding < 4 {
            padding += block;
        }
        let plain = [&[padding as u8], message, &vec![0; padding]].concat();
        let length = (plain.len() as u32).to_be_bytes();
        let body = match &mut self.ciphers {
            None => plain,
            Some((_, to_them)) => {
                let nonce = Nonce::from(to_them.next());
                let payload = Payload { msg: &plain, aad: &length };
                to_them.cipher.encrypt(&nonce, payload).unwrap()
            }
        };
        self.writer.write_all(&[&length, &body[..]].concat())
    }

    fn receive(&mut self) -> io::Result<Vec<u8>> {
        loop {
            let mut length = [0; 4];
            self.reader.read_exact(&mut length)?;
            let count = u32::from_be_bytes(length) as usize;
            assert!(count < 300_000, "that isn't a message");
            let mut body = vec![0; count + if self.ciphers.is_some() { 16 } else { 0 }];
            self.reader.read_exact(&mut body)?;
            if let Some((from_them, _)) = &mut self.ciphers {
                let nonce = Nonce::from(from_them.next());
                let payload = Payload { msg: &body, aad: &length };
                body = from_them.cipher.decrypt(&nonce, payload).expect("a sealed message");
            }
            let message = body[1..body.len() - usize::from(body[0])].to_vec();
            // "Ignore this", "a note for you" and "what else I can do".
            if !matches!(message[0], 2 | 4 | 7) {
                return Ok(message);
            }
        }
    }
}

fn serve(stream: TcpStream, door: &Door, signer: &Signer, disk: &Mutex<Disk>) -> io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut writer = stream;
    writer.write_all(format!("{OURS}\r\n").as_bytes())?;
    let mut theirs = String::new();
    reader.read_line(&mut theirs)?;
    let mut wire = Wire { reader, writer, ciphers: None };
    let session = exchange_keys(&mut wire, theirs.trim_end(), signer)?;

    assert_eq!(wire.receive()?[0], 5);
    wire.send(&[&[6], &text(b"ssh-userauth")[..]].concat())?;
    while !let_in(&wire.receive()?, &session, door, disk, &mut wire)? {}
    talk(&mut wire, disk)
}

/// Agrees on keys for the ciphers. Returns the number of the session.
fn exchange_keys(wire: &mut Wire, theirs: &str, signer: &Signer) -> io::Result<[u8; 32]> {
    let cipher = "aes256-gcm@openssh.com";
    let lists = [
        "curve25519-sha256",
        "ssh-ed25519",
        cipher,
        cipher,
        "hmac-sha2-256",
        "hmac-sha2-256",
        "none",
        "none",
        "",
        "",
    ];
    let lists: Vec<u8> = lists.iter().flat_map(|list| text(list.as_bytes())).collect();
    let ours = [&[20][..], &[7; 16], &lists, &[0; 5]].concat();
    wire.send(&ours)?;
    let their_lists = wire.receive()?;
    assert_eq!(their_lists[0], 20);
    let hello = wire.receive()?;
    assert_eq!(hello[0], 30);
    let their_point: [u8; 32] = Pieces(&hello[1..]).bytes().try_into().unwrap();

    let mut secret = [0; 32];
    getrandom::fill(&mut secret).unwrap();
    let point = MontgomeryPoint::mul_base_clamped(secret).to_bytes();
    let shared = number(&MontgomeryPoint(their_point).mul_clamped(secret).to_bytes());
    let hash: [u8; 32] = Sha256::digest(
        [
            text(theirs.as_bytes()),
            text(OURS.as_bytes()),
            text(&their_lists),
            text(&ours),
            text(&signer.blob()),
            text(&their_point),
            text(&point),
            shared.clone(),
        ]
        .concat(),
    )
    .into();
    let answer = [text(&signer.blob()), text(&point), text(&signer.sign(&hash))].concat();
    wire.send(&[&[31], &answer[..]].concat())?;
    wire.send(&[21])?;
    assert_eq!(wire.receive()?[0], 21);

    let key = |letter: u8| -> [u8; 32] {
        Sha256::digest([&shared[..], &hash, &[letter], &hash].concat()).into()
    };
    let cipher = |nonce, letter| Cipher {
        cipher: Aes256Gcm::new(&key(letter).into()),
        nonce: key(nonce)[..12].try_into().unwrap(),
    };
    wire.ciphers = Some((cipher(b'A', b'C'), cipher(b'B', b'D')));
    Ok(hash)
}

fn let_in(
    message: &[u8],
    session: &[u8; 32],
    door: &Door,
    disk: &Mutex<Disk>,
    wire: &mut Wire,
) -> io::Result<bool> {
    let mut pieces = Pieces(message);
    assert_eq!(pieces.byte(), 50);
    let (user, _service, way) = (pieces.text(), pieces.text(), pieces.text());
    let is_right = match way.as_str() {
        "password" => {
            lock(disk).tries += 1;
            assert_eq!(pieces.byte(), 0);
            Some(pieces.text()) == door.password
        }
        "publickey" => {
            let is_signature = pieces.byte() == 1;
            let (kind, key) = (pieces.text(), pieces.bytes());
            let is_known = door.key == Some(format!("{kind} {}", BASE64.encode(key)));
            if is_known && !is_signature {
                // It wants to know first whether it's worth asking for the password.
                wire.send(&[&[60], &text(kind.as_bytes())[..], &text(key)].concat())?;
                return Ok(false);
            }
            let signed = message.len() - pieces.0.len();
            is_known && {
                lock(disk).tries += 1;
                let public = Pieces(&key[text(kind.as_bytes()).len()..]).bytes();
                let mut signature = Pieces(pieces.bytes());
                assert_eq!(signature.text(), "ssh-ed25519");
                let whole = [&text(session)[..], &message[..signed]].concat();
                is_signed(public.try_into().unwrap(), signature.bytes(), &whole)
            }
        }
        _ => false,
    };
    if is_right && user == door.user {
        wire.send(&[52])?;
        return Ok(true);
    }
    wire.send(&[&[51], &text(b"publickey,password")[..], &[0]].concat())?;
    Ok(false)
}

/// Answers everything on the one channel that there is, until they hang up.
fn talk(wire: &mut Wire, disk: &Mutex<Disk>) -> io::Result<()> {
    let mut them = 0_u32;
    let mut files = Files { disk, handles: BTreeMap::new(), next: 0 };
    let mut waiting = Vec::new();
    loop {
        let message = wire.receive()?;
        let mut pieces = Pieces(&message);
        match pieces.byte() {
            90 => {
                assert_eq!(pieces.text(), "session");
                them = pieces.u32();
                let numbers = [them, 0, u32::MAX / 2, 32_768].map(u32::to_be_bytes).concat();
                wire.send(&[&[91], &numbers[..]].concat())?;
            }
            // A question about the whole connection.
            80 => {
                let _name = pieces.text();
                if pieces.byte() == 1 {
                    wire.send(&[82])?;
                }
            }
            98 => {
                let (_channel, kind) = (pieces.u32(), pieces.text());
                let wants_answer = pieces.byte() == 1;
                let is_good = kind == "subsystem" && pieces.text() == "sftp";
                if wants_answer {
                    let answer = if is_good { 99 } else { 100 };
                    wire.send(&[&[answer], &them.to_be_bytes()[..]].concat())?;
                }
            }
            94 => {
                let _channel = pieces.u32();
                waiting.extend_from_slice(pieces.bytes());
                while let Some(length) = waiting.first_chunk::<4>() {
                    let end = 4 + u32::from_be_bytes(*length) as usize;
                    if waiting.len() < end {
                        break;
                    }
                    let request: Vec<u8> = waiting.drain(..end).skip(4).collect();
                    let answer = text(&text(&files.answer(&request)));
                    // The outer length belongs to SSH and the inner one to SFTP.
                    wire.send(&[&[94], &them.to_be_bytes()[..], &answer].concat())?;
                }
            }
            // No more is coming.
            96 => {
                let good = [text(b"exit-status"), vec![0], vec![0; 4]].concat();
                wire.send(&[&[98], &them.to_be_bytes()[..], &good].concat())?;
                wire.send(&[&[96], &them.to_be_bytes()[..]].concat())?;
                wire.send(&[&[97], &them.to_be_bytes()[..]].concat())?;
            }
            1 | 97 => return Ok(()),
            _ => {}
        }
    }
}

/// The part that is about files.
struct Files<'a> {
    disk: &'a Mutex<Disk>,
    handles: BTreeMap<u32, String>,
    next: u32,
}

const GOOD: u32 = 0;
const MISSING: u32 = 2;
const FAILURE: u32 = 4;

impl Files<'_> {
    fn answer(&mut self, request: &[u8]) -> Vec<u8> {
        let mut pieces = Pieces(request);
        let kind = pieces.byte();
        if kind == 1 {
            return [&[2], &3_u32.to_be_bytes()[..]].concat();
        }
        let id = pieces.u32().to_be_bytes();
        let status = |code: u32| {
            let words = text(if code == GOOD { b"Success" } else { b"Failure" });
            [&[101], &id[..], &code.to_be_bytes(), &words, &text(b"")].concat()
        };
        let mut disk = lock(self.disk);
        let whole = |path: String| {
            let path = if path.starts_with('/') { path } else { format!("/home/{path}") };
            path.replace("/./", "/").trim_end_matches("/.").to_owned()
        };
        let above = |path: &str| path.rsplit_once('/').map_or("", |(above, _)| above).to_owned();
        match kind {
            // Open.
            3 => {
                let path = whole(pieces.text());
                if !disk.folders.contains(&above(&path)) {
                    return status(MISSING);
                }
                disk.files.insert(path.clone(), Vec::new());
                self.next += 1;
                self.handles.insert(self.next, path);
                [&[102], &id[..], &text(&self.next.to_be_bytes())].concat()
            }
            // Close.
            4 => status(GOOD),
            // Write.
            6 => {
                let handle = Pieces(pieces.bytes()).u32();
                let (at, bytes) = (pieces.u64() as usize, pieces.bytes());
                let file = disk.files.get_mut(&self.handles[&handle]).unwrap();
                file.resize(file.len().max(at + bytes.len()), 0);
                file[at..at + bytes.len()].copy_from_slice(bytes);
                status(GOOD)
            }
            // What is it, or is it there at all?
            7 | 17 => {
                let path = whole(pieces.text());
                let mode: u32 = match () {
                    () if disk.folders.contains(&path) => 0o40755,
                    () if disk.files.contains_key(&path) => 0o100_644,
                    () => return status(MISSING),
                };
                [&[105], &id[..], &4_u32.to_be_bytes(), &mode.to_be_bytes()].concat()
            }
            // Its times and permissions.
            9 | 10 => status(GOOD),
            // Remove.
            13 => {
                let path = whole(pieces.text());
                status(if disk.files.remove(&path).is_some() { GOOD } else { MISSING })
            }
            // Make a folder.
            14 => {
                let path = whole(pieces.text());
                let is_possible = disk.folders.contains(&above(&path));
                status(if is_possible && disk.folders.insert(path) { GOOD } else { FAILURE })
            }
            // The whole path.
            16 => {
                let path = whole(pieces.text());
                let name = text(path.as_bytes());
                [&[104], &id[..], &1_u32.to_be_bytes(), &name, &name, &[0; 4]].concat()
            }
            // Rename. Many servers don't replace anything.
            18 => {
                let (from, to) = (whole(pieces.text()), whole(pieces.text()));
                if disk.files.contains_key(&to) {
                    return status(FAILURE);
                }
                let Some(bytes) = disk.files.remove(&from) else { return status(MISSING) };
                disk.files.insert(to, bytes);
                status(GOOD)
            }
            _ => status(8),
        }
    }
}
