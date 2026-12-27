//! Encrypted connections between a teacher console and student PCs.
//!
//! Each device has a long-term key pair. A student PC learns a console's public
//! key from an enrolment file that an administrator installs. The console learns
//! the student PC's key the first time it connects, together with proof that it
//! holds the enrolment token. From then on each side accepts only that key.
//!
//! Either side may open the TCP connection. The Noise handshake is the same both
//! ways, and nothing about either device is sent before it completes.

mod backoff;
pub mod discover;
mod enrol;
mod handshake;
mod identity;
mod link;

pub use backoff::Backoff;
pub use enrol::{EnrolmentError, EnrolmentFile, Token};
pub use handshake::{HANDSHAKE_TIMEOUT, Secured, accept, connect};
pub use identity::{Identity, fingerprint};
pub use link::{CloseReason, LinkOptions, LinkReceiver, LinkSender, SendError, start};

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("the network connection failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("the other device did not answer in time")]
    TimedOut,
    #[error("the secure handshake failed: {0}")]
    Handshake(snow::Error),
    #[error("a different device answered than the one expected")]
    WrongPeer,
    #[error("Windows could not provide secure random numbers")]
    NoRandomness,
}

impl From<snow::Error> for LinkError {
    fn from(error: snow::Error) -> Self {
        Self::Handshake(error)
    }
}
