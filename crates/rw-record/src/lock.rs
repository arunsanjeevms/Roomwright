//! Keys that only a password opens.

use std::{fmt, io};

use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use rw_policy::password::stretch;
use zeroize::Zeroizing;

const NONCE: usize = 24;
const TAG: usize = 16;
/// What encryption adds to every piece.
pub(crate) const EXTRA: usize = NONCE + TAG;
pub(crate) const LOCK: usize = 4 + 16 + 32 + EXTRA;
/// Whoever has a file can try out passwords for as long as they like, so every try has
/// to take a while.
pub(crate) const ROUNDS: u32 = 600_000;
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

pub(crate) fn random<const COUNT: usize>() -> Result<[u8; COUNT], KeyError> {
    let mut bytes = [0; COUNT];
    getrandom::fill(&mut bytes).map_err(|_| KeyError::NoRandomness)?;
    Ok(bytes)
}

pub(crate) fn cipher(key: &[u8; 32]) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(key.into())
}

/// Encrypts a piece with a nonce of its own. With 24 random bytes no two are ever the
/// same, however often a chunk is written.
pub(crate) fn seal(
    cipher: &XChaCha20Poly1305,
    plain: &[u8],
    place: &[u8],
) -> Result<Vec<u8>, KeyError> {
    let nonce = random::<NONCE>()?;
    let sealed = cipher.encrypt(&XNonce::from(nonce), Payload { msg: plain, aad: place });
    let sealed = sealed.expect("a piece is far below the largest size");
    Ok([&nonce[..], &sealed].concat())
}

pub(crate) fn unseal(cipher: &XChaCha20Poly1305, sealed: &[u8], place: &[u8]) -> Option<Vec<u8>> {
    let (nonce, sealed) = sealed.split_first_chunk::<NONCE>()?;
    cipher.decrypt(&XNonce::from(*nonce), Payload { msg: sealed, aad: place }).ok()
}

/// A key of 32 bytes, locked with a password. It says nothing about either.
///
/// The purpose has to be the same for opening it. So a key never passes for another
/// kind of key that has the same password.
#[derive(Clone, PartialEq, Eq)]
pub struct LockedKey(pub(crate) [u8; LOCK]);

impl LockedKey {
    /// Takes a moment on purpose, like opening it.
    pub fn new(key: &[u8; 32], password: &str, purpose: &[u8]) -> Result<Self, KeyError> {
        Self::with_rounds(key, password, purpose, ROUNDS)
    }

    pub(crate) fn with_rounds(
        key: &[u8; 32],
        password: &str,
        purpose: &[u8],
        rounds: u32,
    ) -> Result<Self, KeyError> {
        if password.chars().count() < SHORTEST_PASSWORD {
            return Err(KeyError::TooShort);
        }
        let salt = random::<16>()?;
        let opener = Zeroizing::new(stretch(password, &salt, rounds));
        let sealed = seal(&cipher(&opener), key, purpose)?;
        let lock = [&rounds.to_be_bytes()[..], &salt, &sealed].concat();
        Ok(Self(lock.try_into().expect("every part has a fixed size")))
    }

    /// `None` if it is another password.
    pub fn open(&self, password: &str, purpose: &[u8]) -> Option<Zeroizing<[u8; 32]>> {
        let (rounds, rest) = self.0.split_first_chunk::<4>()?;
        let (salt, sealed) = rest.split_first_chunk::<16>()?;
        let rounds = u32::from_be_bytes(*rounds);
        if !(1..=MOST_ROUNDS).contains(&rounds) {
            return None;
        }
        let opener = Zeroizing::new(stretch(password, salt, rounds));
        let key = Zeroizing::new(unseal(&cipher(&opener), sealed, purpose)?);
        <[u8; 32]>::try_from(key.as_slice()).ok().map(Zeroizing::new)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok().map(Self)
    }
}

impl fmt::Debug for LockedKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LockedKey(hidden)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [7; 32];

    #[test]
    fn only_the_password_and_the_purpose_together_open_a_key() {
        let locked = LockedKey::with_rounds(&KEY, "blue whale 7", b"doors", 2).unwrap();
        assert_eq!(locked.open("blue whale 7", b"doors").as_deref(), Some(&KEY));
        assert!(locked.open("blue whale 8", b"doors").is_none());
        assert!(locked.open("blue whale 7", b"windows").is_none());
        let again = LockedKey::from_bytes(locked.as_bytes()).unwrap();
        assert!(again == locked && LockedKey::from_bytes(&[0; 5]).is_none());
        assert!(!locked.as_bytes().windows(4).any(|part| part == [7; 4]));
        assert!(!format!("{locked:?}").contains('7'));
        assert_eq!(LockedKey::new(&KEY, "short", b"doors"), Err(KeyError::TooShort));
    }

    #[test]
    fn a_damaged_one_opens_nothing_and_costs_no_time() {
        let locked = LockedKey::with_rounds(&KEY, "blue whale 7", b"doors", 2).unwrap();
        for byte in [0, 4, 30, LOCK - 1] {
            let mut damaged = locked.clone();
            damaged.0[byte] ^= 0x80;
            assert!(damaged.open("blue whale 7", b"doors").is_none(), "{byte}");
        }
    }
}
