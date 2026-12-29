//! A file that nobody can read or change without the key.
//!
//! What is in it is encrypted in chunks, so a player can jump to any place, and the start
//! can still be filled in at the end. The key is in the file as well, locked with a
//! password. The console that made a recording knows the key and never asks for it.

use std::{
    fmt,
    io::{self, Read, Seek, SeekFrom, Write},
};

use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use hmac::{Hmac, Mac};
use rw_policy::password::stretch;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::Store;

const MAGIC: &[u8; 8] = b"RWVAULT1";
const NONCE: usize = 24;
const TAG: usize = 16;
/// What encryption adds to every piece.
const EXTRA: usize = NONCE + TAG;
const HEADER: usize = 8 + LOCK + 16 + EXTRA;
const LOCK: usize = 4 + 16 + 32 + EXTRA;
/// Bytes of a chunk before it is encrypted.
const CHUNK: usize = 64 * 1024;
const STORED: u64 = (CHUNK + EXTRA) as u64;
/// Whoever has a file can try out passwords for as long as they like, so every try has
/// to take a while.
const ROUNDS: u32 = 600_000;
/// More would keep a PC busy for minutes, and only a damaged file asks for that.
const MOST_ROUNDS: u32 = 10_000_000;
pub const SHORTEST_PASSWORD: usize = 8;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("use at least {SHORTEST_PASSWORD} characters")]
    TooShort,
    #[error("Windows has no random numbers right now")]
    NoRandomness,
}

impl From<KeyError> for io::Error {
    fn from(error: KeyError) -> Self {
        io::Error::other(error)
    }
}

fn random<const COUNT: usize>() -> Result<[u8; COUNT], KeyError> {
    let mut bytes = [0; COUNT];
    getrandom::fill(&mut bytes).map_err(|_| KeyError::NoRandomness)?;
    Ok(bytes)
}

/// Encrypts a piece with a nonce of its own. With 24 random bytes no two are ever the
/// same, however often a chunk is written.
fn seal(cipher: &XChaCha20Poly1305, plain: &[u8], place: &[u8]) -> Result<Vec<u8>, KeyError> {
    let nonce = random::<NONCE>()?;
    let sealed = cipher.encrypt(&XNonce::from(nonce), Payload { msg: plain, aad: place });
    let sealed = sealed.expect("a piece is far below the largest size");
    Ok([&nonce[..], &sealed].concat())
}

fn unseal(cipher: &XChaCha20Poly1305, sealed: &[u8], place: &[u8]) -> Option<Vec<u8>> {
    let (nonce, sealed) = sealed.split_first_chunk::<NONCE>()?;
    cipher.decrypt(&XNonce::from(*nonce), Payload { msg: sealed, aad: place }).ok()
}

/// The key to recordings, locked with a password. It says nothing about either.
#[derive(Clone, PartialEq, Eq)]
pub struct PasswordLock([u8; LOCK]);

impl PasswordLock {
    /// Takes a moment on purpose. `None` if it is another password.
    pub fn open(&self, password: &str) -> Option<RecordingKey> {
        let (rounds, rest) = self.0.split_first_chunk::<4>()?;
        let (salt, sealed) = rest.split_first_chunk::<16>()?;
        let rounds = u32::from_be_bytes(*rounds);
        if !(1..=MOST_ROUNDS).contains(&rounds) {
            return None;
        }
        let opener = Zeroizing::new(stretch(password, salt, rounds));
        let key = Zeroizing::new(unseal(&cipher(&opener), sealed, MAGIC)?);
        let key = Zeroizing::new(<[u8; 32]>::try_from(key.as_slice()).ok()?);
        Some(RecordingKey { key, lock: self.clone() })
    }
}

/// Encrypts recordings and opens them.
#[derive(Clone)]
pub struct RecordingKey {
    key: Zeroizing<[u8; 32]>,
    lock: PasswordLock,
}

impl RecordingKey {
    pub fn new(password: &str) -> Result<Self, KeyError> {
        Self::locked(Zeroizing::new(random()?), password, ROUNDS)
    }

    /// The same key with another password. Files that are there already keep the old one.
    pub fn with_password(&self, password: &str) -> Result<Self, KeyError> {
        Self::locked(self.key.clone(), password, ROUNDS)
    }

    fn locked(key: Zeroizing<[u8; 32]>, password: &str, rounds: u32) -> Result<Self, KeyError> {
        if password.chars().count() < SHORTEST_PASSWORD {
            return Err(KeyError::TooShort);
        }
        let salt = random::<16>()?;
        let opener = Zeroizing::new(stretch(password, &salt, rounds));
        let sealed = seal(&cipher(&opener), key.as_slice(), MAGIC)?;
        let lock = [&rounds.to_be_bytes()[..], &salt, &sealed].concat();
        let lock = PasswordLock(lock.try_into().expect("every part has a fixed size"));
        Ok(Self { key, lock })
    }

    /// For storage only. Callers must protect these bytes before saving them.
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new([self.key.as_slice(), &self.lock.0].concat())
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (key, lock) = bytes.split_first_chunk::<32>()?;
        Some(Self { key: Zeroizing::new(*key), lock: PasswordLock(lock.try_into().ok()?) })
    }

    /// Every file gets its own key, so that no piece of one fits into another.
    fn for_file(&self, id: &[u8]) -> XChaCha20Poly1305 {
        let mut mac = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(self.key.as_slice())
            .expect("HMAC accepts a key of any length");
        mac.update(b"roomwright recording 1");
        mac.update(id);
        cipher(&Zeroizing::new(mac.finalize().into_bytes().into()))
    }
}

impl fmt::Debug for RecordingKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecordingKey(hidden)")
    }
}

impl fmt::Debug for PasswordLock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PasswordLock(hidden)")
    }
}

fn cipher(key: &[u8; 32]) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(key.into())
}

/// Whether what is in the vault can be read.
pub enum Opened<F: Store> {
    Vault(Vault<F>),
    /// None of the keys fits. The password does.
    Locked(PasswordLock),
}

struct Chunk {
    index: u64,
    plain: Zeroizing<Vec<u8>>,
    is_new: bool,
}

/// Reads and writes like the file it stands for.
pub struct Vault<F: Store> {
    file: F,
    cipher: XChaCha20Poly1305,
    /// How much there is, before encryption.
    length: u64,
    at: u64,
    chunk: Option<Chunk>,
}

impl<F: Store> Vault<F> {
    /// Starts a new one in an empty file.
    pub fn create(mut file: F, key: &RecordingKey) -> io::Result<Self> {
        let mut header = Vec::with_capacity(HEADER);
        header.extend(MAGIC);
        header.extend(key.lock.0);
        let id = random::<16>()?;
        header.extend(id);
        let cipher = key.for_file(&id);
        let proof = seal(&cipher, &[], &header)?;
        header.extend(proof);
        file.write_all(&header)?;
        Ok(Self { file, cipher, length: 0, at: 0, chunk: None })
    }

    /// Whether a file begins like a vault.
    pub fn is_one(file: &mut F) -> io::Result<bool> {
        file.seek(SeekFrom::Start(0))?;
        let mut magic = [0; MAGIC.len()];
        match file.read_exact(&mut magic) {
            Ok(()) => Ok(magic == *MAGIC),
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub fn open(mut file: F, keys: &[RecordingKey]) -> io::Result<Opened<F>> {
        file.seek(SeekFrom::Start(0))?;
        let mut header = [0; HEADER];
        file.read_exact(&mut header)?;
        let (known, proof) = header.split_at(HEADER - EXTRA);
        let (rest, id) = known.split_at(known.len() - 16);
        let ciphers = keys.iter().map(|key| key.for_file(id));
        let Some(cipher) = ciphers.into_iter().find(|it| unseal(it, proof, known).is_some()) else {
            let lock = rest[MAGIC.len()..].try_into().map_err(io::Error::other)?;
            return Ok(Opened::Locked(PasswordLock(lock)));
        };
        let stored = file.seek(SeekFrom::End(0))? - HEADER as u64;
        let last = (stored % STORED).saturating_sub(EXTRA as u64);
        let length = stored / STORED * CHUNK as u64 + last;
        let mut vault = Self { file, cipher, length, at: 0, chunk: None };
        // The last chunk is written again and again. If the power failed in the middle
        // of that, only what comes before it is left.
        if last > 0 && vault.turn_to(length / CHUNK as u64).is_err() {
            vault.length -= last;
        }
        Ok(Opened::Vault(vault))
    }

    /// Makes sure that this chunk is the one at hand.
    fn turn_to(&mut self, index: u64) -> io::Result<&mut Chunk> {
        if self.chunk.as_ref().is_none_or(|chunk| chunk.index != index) {
            self.put_back()?;
            let here = index * CHUNK as u64;
            let there = self.length.saturating_sub(here).min(CHUNK as u64) as usize;
            let plain = if there == 0 {
                Vec::with_capacity(CHUNK)
            } else {
                self.file.seek(SeekFrom::Start(HEADER as u64 + index * STORED))?;
                let mut sealed = vec![0; there + EXTRA];
                self.file.read_exact(&mut sealed)?;
                let damaged = || io::Error::new(io::ErrorKind::InvalidData, "it was changed");
                unseal(&self.cipher, &sealed, &index.to_be_bytes()).ok_or_else(damaged)?
            };
            self.chunk = Some(Chunk { index, plain: Zeroizing::new(plain), is_new: false });
        }
        Ok(self.chunk.as_mut().expect("it has just been put there"))
    }

    /// Writes the chunk at hand, if anything in it is new.
    fn put_back(&mut self) -> io::Result<()> {
        if let Some(chunk) = self.chunk.as_mut().filter(|chunk| chunk.is_new) {
            let sealed = seal(&self.cipher, &chunk.plain, &chunk.index.to_be_bytes())?;
            self.file.seek(SeekFrom::Start(HEADER as u64 + chunk.index * STORED))?;
            self.file.write_all(&sealed)?;
            chunk.is_new = false;
        }
        Ok(())
    }
}

impl<F: Store> Read for Vault<F> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.length || out.is_empty() {
            return Ok(0);
        }
        let (index, skip) = (self.at / CHUNK as u64, (self.at % CHUNK as u64) as usize);
        let there = &self.turn_to(index)?.plain[skip..];
        let count = there.len().min(out.len());
        out[..count].copy_from_slice(&there[..count]);
        self.at += count as u64;
        Ok(count)
    }
}

impl<F: Store> Write for Vault<F> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.at > self.length {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let (index, skip) = (self.at / CHUNK as u64, (self.at % CHUNK as u64) as usize);
        let count = bytes.len().min(CHUNK - skip);
        let chunk = self.turn_to(index)?;
        let over = count.min(chunk.plain.len() - skip);
        chunk.plain[skip..skip + over].copy_from_slice(&bytes[..over]);
        chunk.plain.extend(&bytes[over..count]);
        chunk.is_new = true;
        self.at += count as u64;
        self.length = self.length.max(self.at);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.put_back()?;
        self.file.flush()
    }
}

impl<F: Store> Seek for Vault<F> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(offset) => self.length.checked_add_signed(offset),
            SeekFrom::Current(offset) => self.at.checked_add_signed(offset),
        };
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

impl<F: Store> Store for Vault<F> {
    fn cut(&mut self, length: u64) -> io::Result<()> {
        if length >= self.length {
            return Ok(());
        }
        let (index, left) = (length / CHUNK as u64, (length % CHUNK as u64) as usize);
        let chunk = self.turn_to(index)?;
        chunk.plain.truncate(left);
        chunk.is_new = left > 0;
        self.length = length;
        self.put_back()?;
        let last = if left > 0 { (left + EXTRA) as u64 } else { 0 };
        self.file.cut(HEADER as u64 + index * STORED + last)
    }
}

impl<F: Store> Drop for Vault<F> {
    fn drop(&mut self) {
        // Whoever cares about errors has flushed it before.
        let _ = self.put_back();
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    const PASSWORD: &str = "blue whale 7";

    fn key() -> RecordingKey {
        RecordingKey::locked(Zeroizing::new([9; 32]), PASSWORD, 2).unwrap()
    }

    fn open(bytes: Vec<u8>) -> Vault<Cursor<Vec<u8>>> {
        match Vault::open(Cursor::new(bytes), &[key()]).unwrap() {
            Opened::Vault(vault) => vault,
            Opened::Locked(_) => panic!("the key has to fit"),
        }
    }

    fn pattern(length: usize) -> Vec<u8> {
        (0..length).map(|index| (index / 7 + index) as u8).collect()
    }

    fn filled(plain: &[u8]) -> Vec<u8> {
        let mut vault = Vault::create(Cursor::new(Vec::new()), &key()).unwrap();
        for piece in plain.chunks(10_007) {
            vault.write_all(piece).unwrap();
            vault.flush().unwrap();
        }
        vault.file.get_ref().clone()
    }

    fn read(vault: &mut Vault<Cursor<Vec<u8>>>) -> Vec<u8> {
        let mut out = Vec::new();
        vault.seek(SeekFrom::Start(0)).unwrap();
        vault.read_to_end(&mut out).unwrap();
        out
    }

    #[test]
    fn what_goes_in_comes_out_at_any_length() {
        for length in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK, 3 * CHUNK + 17] {
            let plain = pattern(length);
            let bytes = filled(&plain);
            assert_eq!(bytes.len(), HEADER + length + length.div_ceil(CHUNK) * EXTRA);
            assert!(length < 50 || !bytes.windows(20).any(|it| it == &plain[10..30]));
            let mut vault = open(bytes);
            assert_eq!(vault.seek(SeekFrom::End(0)).unwrap(), length as u64);
            assert_eq!(read(&mut vault), plain);
        }
    }

    #[test]
    fn it_can_be_changed_anywhere_and_cut() {
        let mut plain = pattern(2 * CHUNK + 100);
        let mut vault = open(filled(&plain));
        for at in [0, 28, CHUNK - 5, 2 * CHUNK + 95] {
            vault.seek(SeekFrom::Start(at as u64)).unwrap();
            vault.write_all(&[1, 2, 3, 4, 5, 6, 7, 8, 9]).unwrap();
            plain.resize(plain.len().max(at + 9), 0);
            plain[at..at + 9].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9]);
        }
        assert_eq!(read(&mut vault), plain);
        for length in [2 * CHUNK + 3, 2 * CHUNK, CHUNK + 1, 0] {
            vault.cut(length as u64).unwrap();
            vault.flush().unwrap();
            let mut again = open(vault.file.get_ref().clone());
            assert_eq!(read(&mut again), plain[..length]);
        }
    }

    #[test]
    fn a_chunk_that_was_only_half_written_is_left_out() {
        let plain = pattern(CHUNK + 5000);
        let mut bytes = filled(&plain);
        let place = bytes.len() - 300;
        bytes[place] ^= 1;
        assert_eq!(read(&mut open(bytes)), plain[..CHUNK]);
    }

    #[test]
    fn changes_and_swapped_chunks_are_noticed() {
        let plain = pattern(3 * CHUNK);
        let bytes = filled(&plain);
        let mut changed = bytes.clone();
        changed[HEADER + 40] ^= 1;
        let error = open(changed).read(&mut [0; 10]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        let mut swapped = bytes;
        let (first, second) = swapped[HEADER..].split_at_mut(STORED as usize);
        first.swap_with_slice(&mut second[..STORED as usize]);
        assert!(open(swapped).read(&mut [0; 10]).is_err());
    }

    #[test]
    fn without_the_key_it_takes_the_password() {
        let bytes = filled(b"what was on the screen");
        let stranger = RecordingKey::locked(Zeroizing::new([1; 32]), PASSWORD, 2).unwrap();
        let Opened::Locked(lock) = Vault::open(Cursor::new(bytes.clone()), &[stranger]).unwrap()
        else {
            panic!("another key must not fit, whatever its password is");
        };
        assert!(lock.open("blue whale 8").is_none());
        let key = lock.open(PASSWORD).unwrap();
        let Opened::Vault(mut vault) = Vault::open(Cursor::new(bytes), &[key]).unwrap() else {
            panic!("the password has to lead to the key");
        };
        assert_eq!(read(&mut vault), b"what was on the screen");
    }

    #[test]
    fn a_new_password_keeps_the_key() {
        let old = key();
        let new = RecordingKey::locked(old.key.clone(), "red panda 12", 3).unwrap();
        assert_eq!(new.lock.open("red panda 12").unwrap().key, old.key);
        assert!(new.lock.open(PASSWORD).is_none());
        let kept = RecordingKey::from_bytes(&new.to_bytes()).unwrap();
        assert_eq!((kept.key.clone(), &kept.lock), (new.key.clone(), &new.lock));
        assert!(RecordingKey::from_bytes(&[0; 40]).is_none());
        assert_eq!(RecordingKey::new("seven77").unwrap_err(), KeyError::TooShort);
        assert!(!format!("{kept:?} {:?}", kept.lock).contains('9'));
    }

    #[test]
    fn a_file_can_not_ask_for_endless_work() {
        let mut lock = key().lock;
        lock.0[..4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(lock.open(PASSWORD).is_none());
    }
}
