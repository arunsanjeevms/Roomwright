use std::time::Duration;

use rw_proto::PublicKey;
use snow::{Builder, HandshakeState, StatelessTransportState};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::timeout,
};

use crate::{Identity, LinkError};

/// XX sends both long-term keys encrypted and lets each side check the other's.
/// Neither needs to know the other in advance, which a first connection requires.
const PATTERN: &str = "Noise_XX_25519_ChaChaPoly_SHA256";

/// Mixed into the handshake, so different link versions can't be confused.
const PROLOGUE: &[u8] = b"roomwright link 1";

/// The longest message in this pattern is 96 bytes.
const MAX_MESSAGE: usize = 128;

/// Keeps a stalled or hostile connection from holding resources.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// A connection whose other end has proved which device it is.
///
/// Knowing who the peer is doesn't make it trusted. The caller must still check
/// [`Secured::peer`] against the devices it accepts.
pub struct Secured<S> {
    pub(crate) stream: S,
    pub(crate) transport: StatelessTransportState,
    peer: PublicKey,
    binding: [u8; 32],
}

impl<S> std::fmt::Debug for Secured<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Secured").field("peer", &self.peer).finish_non_exhaustive()
    }
}
