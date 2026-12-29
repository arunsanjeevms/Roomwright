//! The password with which a teacher gives more time at a student's own PC.

use std::fmt;

use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

/// Makes one guess take about a twentieth of a second. A teacher doesn't notice,
/// but whoever tries out a whole dictionary does.
const ROUNDS: u32 = 120_000;
/// More would keep a PC busy for minutes, and only a damaged file asks for that.
const MOST_ROUNDS: u32 = 10_000_000;
const KIND: &str = "pbkdf2-sha256";
const SHORTEST: usize = 4;
const LONGEST: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PasswordError {
    #[error("use at least {SHORTEST} characters")]
    TooShort,
    #[error("use at most {LONGEST} characters")]
    TooLong,
    #[error("the saved password is damaged")]
    Damaged,
}

/// A password that can be checked, but not read. It is kept on student PCs, so it
/// must not give away what the teacher typed.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct HashedPassword {
    rounds: u32,
    salt: [u8; 16],
    hash: [u8; 32],
}

impl HashedPassword {
    /// `salt` has to be random. It makes the same password look different each time.
    pub fn new(password: &str, salt: [u8; 16]) -> Result<Self, PasswordError> {
        match password.chars().count() {
            ..SHORTEST => return Err(PasswordError::TooShort),
            SHORTEST..=LONGEST => {}
            _ => return Err(PasswordError::TooLong),
        }
        Ok(Self { rounds: ROUNDS, salt, hash: stretch(password, &salt, ROUNDS) })
    }

    /// Takes a moment on purpose.
    pub fn is(&self, password: &str) -> bool {
        if password.chars().count() > LONGEST {
            return false;
        }
        let hash = stretch(password, &self.salt, self.rounds);
        // Looks at every byte, so that the time it takes gives nothing away.
        hash.iter().zip(self.hash).fold(0, |differences, (a, b)| differences | (a ^ b)) == 0
    }
}

/// PBKDF2 with HMAC-SHA-256, for exactly one block of output. It makes a key out of a
/// password, and takes the longer the more rounds there are.
pub fn stretch(password: &str, salt: &[u8], rounds: u32) -> [u8; 32] {
    let keyed = Hmac::<Sha256>::new_from_slice(password.as_bytes())
        .expect("HMAC accepts a key of any length");
    let round = |parts: [&[u8]; 2]| -> [u8; 32] {
        let mut mac = keyed.clone();
        for part in parts {
            mac.update(part);
        }
        mac.finalize().into_bytes().into()
    };
    let mut latest = round([salt, &1u32.to_be_bytes()]);
    let mut all = latest;
    for _ in 1..rounds {
        latest = round([&latest, &[]]);
        for (sum, byte) in all.iter_mut().zip(latest) {
            *sum ^= byte;
        }
    }
    all
}

impl fmt::Debug for HashedPassword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HashedPassword(hidden)")
    }
}

impl From<HashedPassword> for String {
    fn from(password: HashedPassword) -> Self {
        let hex = |bytes: &[u8]| bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        let HashedPassword { rounds, salt, hash } = password;
        format!("{KIND}:{rounds}:{}:{}", hex(&salt), hex(&hash))
    }
}

impl TryFrom<String> for HashedPassword {
    type Error = PasswordError;

    fn try_from(text: String) -> Result<Self, PasswordError> {
        let read = || {
            let mut parts = text.split(':');
            let (kind, rounds) = (parts.next()?, parts.next()?.parse().ok()?);
            let (salt, hash) = (from_hex(parts.next()?)?, from_hex(parts.next()?)?);
            let is_ours = kind == KIND && parts.next().is_none();
            (is_ours && (1..=MOST_ROUNDS).contains(&rounds)).then_some(Self { rounds, salt, hash })
        };
        read().ok_or(PasswordError::Damaged)
    }
}

fn from_hex<const LENGTH: usize>(text: &str) -> Option<[u8; LENGTH]> {
    let mut bytes = [0; LENGTH];
    if text.len() != LENGTH * 2 || !text.is_ascii() {
        return None;
    }
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_computes_what_others_do() {
        let hex = |rounds| -> String {
            let hash = stretch("password", b"salt", rounds);
            hash.iter().map(|byte| format!("{byte:02x}")).collect()
        };
        for (rounds, expected) in [
            (1, "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"),
            (2, "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43"),
            (4096, "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a"),
        ] {
            assert_eq!(hex(rounds), expected);
        }
    }

    #[test]
    fn only_the_right_password_fits() {
        let password = HashedPassword::new("Föhn 7!", [7; 16]).unwrap();
        assert!(password.is("Föhn 7!"));
        for wrong in ["föhn 7!", "Föhn 7", "", &"x".repeat(5000)] {
            assert!(!password.is(wrong), "{wrong}");
        }
        assert_ne!(password, HashedPassword::new("Föhn 7!", [8; 16]).unwrap());
    }

    #[test]
    fn it_needs_a_sensible_length() {
        assert_eq!(HashedPassword::new("abc", [0; 16]), Err(PasswordError::TooShort));
        assert_eq!(HashedPassword::new(&"x".repeat(201), [0; 16]), Err(PasswordError::TooLong));
        assert_eq!(PasswordError::TooShort.to_string(), "use at least 4 characters");
    }

    #[test]
    fn it_is_saved_as_text_that_gives_nothing_away() {
        let password = HashedPassword::new("open sesame", [0xA5; 16]).unwrap();
        let text = String::from(password.clone());
        assert!(text.starts_with("pbkdf2-sha256:120000:a5a5"), "{text}");
        assert!(!format!("{password:?} {text}").contains("sesame"));
        let bytes = postcard::to_stdvec(&password).unwrap();
        assert_eq!(postcard::from_bytes::<HashedPassword>(&bytes).unwrap(), password);
        for damaged in [
            "",
            "open sesame",
            &text[..text.len() - 1],
            &text.replace("120000", "0"),
            &text.replace("120000", "4000000000"),
            &text.replace("pbkdf2", "md5"),
            &format!("{text}:more"),
            &text.replacen("a5", "é", 1),
        ] {
            let read = HashedPassword::try_from(damaged.to_owned());
            assert_eq!(read, Err(PasswordError::Damaged), "{damaged}");
        }
    }
}
