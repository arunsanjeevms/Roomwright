use std::fmt;

use rw_proto::PublicKey;
use sha2::{Digest, Sha256};
use snow::{
    params::DHChoice,
    resolvers::{CryptoResolver, DefaultResolver},
};
use zeroize::Zeroizing;

use crate::LinkError;

/// This device's long-term key pair.
pub struct Identity {
    private: Zeroizing<[u8; 32]>,
    public: PublicKey,
}

impl Identity {
    pub fn generate() -> Result<Self, LinkError> {
        let mut private = Zeroizing::new([0u8; 32]);
        getrandom::fill(private.as_mut_slice()).map_err(|_| LinkError::NoRandomness)?;
        Self::from_private(private)
    }

    /// Rebuilds the pair from a stored private key. The public half is always
    /// derived, so the two can't drift apart in storage.
    pub fn from_private(private: Zeroizing<[u8; 32]>) -> Result<Self, LinkError> {
        let unsupported = snow::Error::Init(snow::error::InitStage::GetDhImpl);
        let mut dh = DefaultResolver.resolve_dh(&DHChoice::Curve25519).ok_or(unsupported)?;
        dh.set(private.as_slice());
        let public = dh.pubkey().try_into().map_err(|_| snow::Error::Dh)?;
        Ok(Self { private, public: PublicKey(public) })
    }

    pub fn public(&self) -> PublicKey {
        self.public
    }

    /// For storage only. Callers must protect these bytes before saving them.
    pub fn private_bytes(&self) -> &[u8; 32] {
        &self.private
    }
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Identity({:?})", self.public)
    }
}

/// A short code for a key that two people can read out and compare.
pub fn fingerprint(key: &PublicKey) -> String {
    let digest = Sha256::new().chain_update(b"roomwright fingerprint 1").chain_update(key.0);
    let code = data_encoding::BASE32_NOPAD.encode(&digest.finalize()[..10]);
    let groups: Vec<&str> = (0..code.len()).step_by(4).map(|i| &code[i..i + 4]).collect();
    groups.join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_key_gives_back_the_same_identity() {
        let first = Identity::generate().unwrap();
        let stored = Zeroizing::new(*first.private_bytes());
        assert_eq!(Identity::from_private(stored).unwrap().public(), first.public());
    }

    /// RFC 7748, section 6.1.
    #[test]
    fn public_keys_match_the_published_test_vectors() {
        for (private, public) in [
            (
                "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a",
                "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a",
            ),
            (
                "5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb",
                "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f",
            ),
        ] {
            let private = Zeroizing::new(PublicKey::from_hex(private).unwrap().0);
            assert_eq!(Identity::from_private(private).unwrap().public().to_hex(), public);
        }
    }

    #[test]
    fn fingerprints_are_readable_and_differ() {
        let a = fingerprint(&Identity::generate().unwrap().public());
        let b = fingerprint(&Identity::generate().unwrap().public());
        assert_eq!(a.len(), 19);
        assert_eq!(a.split('-').count(), 4);
        assert_ne!(a, b);
    }

    #[test]
    fn debug_output_hides_the_private_key() {
        let identity = Identity::generate().unwrap();
        let private = PublicKey(*identity.private_bytes()).to_hex();
        assert!(!format!("{identity:?}").contains(&private[..12]));
    }
}
