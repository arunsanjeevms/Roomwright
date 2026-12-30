use std::fmt;

use hmac::{Hmac, KeyInit, Mac};
use jiff::Timestamp;
use rw_proto::{PublicKey, Role};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::LinkError;

const FORMAT: u32 = 1;
const PROOF_LABEL: &[u8] = b"roomwright enrolment 1";
const PRINT_LABEL: &[u8] = b"roomwright fingerprint 1";

#[derive(Debug, thiserror::Error)]
pub enum EnrolmentError {
    #[error("this is not a valid enrolment file: {0}")]
    Unreadable(#[from] toml::de::Error),
    #[error("the enrolment file could not be written: {0}")]
    Unwritable(#[from] toml::ser::Error),
    #[error("this enrolment file was made by a newer version of Roomwright")]
    TooNew,
    #[error("this enrolment file expired on {0}")]
    Expired(Timestamp),
}

/// A shared secret that proves a PC was set up by an administrator.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(Zeroizing<[u8; 32]>);

impl Token {
    pub fn generate() -> Result<Self, LinkError> {
        let mut bytes = Zeroizing::new([0u8; 32]);
        getrandom::fill(bytes.as_mut_slice()).map_err(|_| LinkError::NoRandomness)?;
        Ok(Self(bytes))
    }

    /// Proves this token is held without revealing it.
    ///
    /// `binding` is unique to one encrypted connection, so a proof captured from
    /// one connection is worthless on any other.
    pub fn prove(&self, binding: &[u8; 32], student: &PublicKey) -> [u8; 32] {
        self.mac(binding, student).finalize().into_bytes().into()
    }

    /// Checks a proof in constant time.
    pub fn verify(&self, binding: &[u8; 32], student: &PublicKey, proof: &[u8; 32]) -> bool {
        self.mac(binding, student).verify_slice(proof).is_ok()
    }

    /// Tells whether this is a token that was used before, without giving it away.
    pub fn fingerprint(&self) -> String {
        let hash = Sha256::new().chain_update(PRINT_LABEL).chain_update(self.0.as_slice());
        data_encoding::BASE32_NOPAD.encode(&hash.finalize())
    }

    fn mac(&self, binding: &[u8; 32], student: &PublicKey) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.0.as_slice())
            .expect("HMAC accepts a key of any length");
        for part in [PROOF_LABEL, binding, &student.0] {
            mac.update(part);
        }
        mac
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(hidden)")
    }
}

impl Serialize for Token {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&data_encoding::BASE32_NOPAD.encode(self.0.as_slice()))
    }
}

impl<'de> Deserialize<'de> for Token {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Zeroizing::new(String::deserialize(deserializer)?);
        let bytes = data_encoding::BASE32_NOPAD
            .decode(text.trim().as_bytes())
            .map(Zeroizing::new)
            .map_err(|_| de::Error::custom("the token is damaged"))?;
        let bytes = bytes
            .as_slice()
            .try_into()
            .map_err(|_| de::Error::custom("the token has the wrong length"))?;
        Ok(Self(Zeroizing::new(bytes)))
    }
}

/// What an administrator installs on a student PC so that it trusts one console.
///
/// The file is a secret until it expires, because anyone holding it can enrol a
/// PC with that console.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrolmentFile {
    pub format: u32,
    pub school: String,
    /// Shown to students as the person or room that can see their screen.
    pub console_name: String,
    pub console_key: PublicKey,
    pub role: Role,
    pub token: Token,
    /// Where to reach the console, for networks where the student PC has to be
    /// the one that connects. Empty means it waits to be contacted.
    #[serde(default)]
    pub console_addresses: Vec<String>,
    /// Whether an administrator may have the PC note the address and the title of each
    /// web page, and not only what the website is called.
    #[serde(default)]
    pub may_note_pages: bool,
    /// Whether a teacher may ask students to switch their camera on.
    #[serde(default)]
    pub may_ask_for_camera: bool,
    pub expires: Timestamp,
}

impl EnrolmentFile {
    pub fn new(
        school: impl Into<String>,
        console_name: impl Into<String>,
        console_key: PublicKey,
        role: Role,
        expires: Timestamp,
    ) -> Result<Self, LinkError> {
        Ok(Self {
            format: FORMAT,
            school: school.into(),
            console_name: console_name.into(),
            console_key,
            role,
            token: Token::generate()?,
            console_addresses: Vec::new(),
            may_note_pages: false,
            may_ask_for_camera: false,
            expires,
        })
    }

    pub fn to_text(&self) -> Result<String, EnrolmentError> {
        Ok(format!(
            "# Roomwright enrolment file. Keep it private until it expires: anyone who\n\
             # has it can add a PC to this console.\n\n{}",
            toml::to_string(self)?
        ))
    }

    /// Reads a file and checks that it can still be used at `now`.
    pub fn from_text(text: &str, now: Timestamp) -> Result<Self, EnrolmentError> {
        #[derive(Deserialize)]
        struct FormatOnly {
            format: u32,
        }
        // Read the version first: a newer file may not parse as this one at all.
        if toml::from_str::<FormatOnly>(text)?.format > FORMAT {
            return Err(EnrolmentError::TooNew);
        }
        let file: Self = toml::from_str(text)?;
        if file.expires <= now {
            return Err(EnrolmentError::Expired(file.expires));
        }
        Ok(file)
    }
}

#[cfg(test)]
mod tests {
    use jiff::ToSpan;

    use super::*;

    fn now() -> Timestamp {
        "2026-12-27T12:00:00Z".parse().unwrap()
    }

    fn sample() -> EnrolmentFile {
        let expires = now() + 48.hours();
        EnrolmentFile::new("Hill Road", "Room 12", PublicKey([7; 32]), Role::Teacher, expires)
            .unwrap()
    }

    #[test]
    fn file_round_trips() {
        let mut file = sample();
        file.console_addresses = vec!["10.0.4.2:47800".into()];
        file.may_note_pages = true;
        file.may_ask_for_camera = true;
        assert_eq!(EnrolmentFile::from_text(&file.to_text().unwrap(), now()).unwrap(), file);
    }

    #[test]
    fn expired_newer_and_damaged_files_are_refused() {
        let file = sample();
        let text = file.to_text().unwrap();
        let late = file.expires + 1.second();
        assert!(matches!(EnrolmentFile::from_text(&text, late), Err(EnrolmentError::Expired(_))));

        let newer = "format = 2\nsomething_new = true\n";
        assert!(matches!(EnrolmentFile::from_text(newer, now()), Err(EnrolmentError::TooNew)));
        let short = text.replace("may_note_pages = false\nmay_ask_for_camera = false\n", "");
        assert!(short != text && EnrolmentFile::from_text(&short, now()).unwrap() == file);

        for damaged in [
            text.replace("console_key = \"07", "console_key = \"zz"),
            text.replace("role = \"teacher\"", "role = \"owner\""),
            "not toml at all [".to_owned(),
        ] {
            let result = EnrolmentFile::from_text(&damaged, now());
            assert!(matches!(result, Err(EnrolmentError::Unreadable(_))), "{result:?}");
        }
    }

    #[test]
    fn a_proof_only_works_for_its_own_connection_and_device() {
        let token = Token::generate().unwrap();
        let (binding, student) = ([1; 32], PublicKey([2; 32]));
        let proof = token.prove(&binding, &student);
        assert!(token.verify(&binding, &student, &proof));
        assert!(!token.verify(&[9; 32], &student, &proof));
        assert!(!token.verify(&binding, &PublicKey([3; 32]), &proof));
        assert!(!Token::generate().unwrap().verify(&binding, &student, &proof));
    }

    #[test]
    fn a_fingerprint_tells_tokens_apart_and_hides_them() {
        let (token, other) = (Token::generate().unwrap(), Token::generate().unwrap());
        assert_eq!(token.fingerprint(), token.clone().fingerprint());
        assert_ne!(token.fingerprint(), other.fingerprint());
        let secret = data_encoding::BASE32_NOPAD.encode(token.0.as_slice());
        assert!(!token.fingerprint().contains(&secret[..8]));
    }

    #[test]
    fn debug_output_hides_the_token() {
        let file = sample();
        let secret = data_encoding::BASE32_NOPAD.encode(file.token.0.as_slice());
        assert!(!format!("{file:?}").contains(&secret));
    }
}
