use std::fmt;

use hmac::{Hmac, KeyInit, Mac};
use jiff::Timestamp;
use rw_proto::{PublicKey, Role};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::LinkError;

const FORMAT: u32 = 1;
const PROOF_LABEL: &[u8] = b"roomwright enrolment 1";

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

    fn mac(&self, binding: &[u8; 32], student: &PublicKey) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.0.as_slice())
            .expect("HMAC accepts a key of any length");
        for part in [PROOF_LABEL, binding, &student.0] {
            mac.update(part);
        }
        mac
    }
}
