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
