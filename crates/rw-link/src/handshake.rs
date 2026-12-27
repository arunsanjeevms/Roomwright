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

impl<S> Secured<S> {
    pub fn peer(&self) -> PublicKey {
        self.peer
    }

    /// A value unique to this connection and equal on both ends.
    pub fn binding(&self) -> &[u8; 32] {
        &self.binding
    }
}

/// Runs the handshake on a connection this device opened.
///
/// With `expected` set, any other device is refused before it learns who we are.
pub async fn connect<S>(
    mut stream: S,
    me: &Identity,
    expected: Option<&PublicKey>,
) -> Result<Secured<S>, LinkError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    within_time(async {
        let mut noise = builder(me)?.build_initiator()?;
        send(&mut stream, &mut noise).await?;
        receive(&mut stream, &mut noise).await?;
        if expected.is_some_and(|key| Some(*key) != peer_key(&noise)) {
            return Err(LinkError::WrongPeer);
        }
        send(&mut stream, &mut noise).await?;
        finish(stream, noise)
    })
    .await
}

/// Runs the handshake on a connection the other device opened.
pub async fn accept<S>(mut stream: S, me: &Identity) -> Result<Secured<S>, LinkError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    within_time(async {
        let mut noise = builder(me)?.build_responder()?;
        receive(&mut stream, &mut noise).await?;
        send(&mut stream, &mut noise).await?;
        receive(&mut stream, &mut noise).await?;
        finish(stream, noise)
    })
    .await
}

async fn within_time<T>(
    handshake: impl Future<Output = Result<T, LinkError>>,
) -> Result<T, LinkError> {
    timeout(HANDSHAKE_TIMEOUT, handshake).await.unwrap_or(Err(LinkError::TimedOut))
}

fn builder(me: &Identity) -> Result<Builder<'_>, LinkError> {
    let params = PATTERN.parse()?;
    Ok(Builder::new(params).local_private_key(me.private_bytes())?.prologue(PROLOGUE)?)
}

fn peer_key(noise: &HandshakeState) -> Option<PublicKey> {
    noise.get_remote_static()?.try_into().ok().map(PublicKey)
}

fn finish<S>(stream: S, noise: HandshakeState) -> Result<Secured<S>, LinkError> {
    let peer = peer_key(&noise).ok_or(snow::Error::Dh)?;
    let binding = noise.get_handshake_hash().try_into().map_err(|_| snow::Error::Input)?;
    let transport = noise.into_stateless_transport_mode()?;
    Ok(Secured { stream, transport, peer, binding })
}

async fn send<S: AsyncWrite + Unpin>(
    stream: &mut S,
    noise: &mut HandshakeState,
) -> Result<(), LinkError> {
    let mut wire = [0u8; 2 + MAX_MESSAGE];
    let size = noise.write_message(&[], &mut wire[2..])?;
    wire[..2].copy_from_slice(&(size as u16).to_be_bytes());
    stream.write_all(&wire[..2 + size]).await?;
    stream.flush().await?;
    Ok(())
}

async fn receive<S: AsyncRead + Unpin>(
    stream: &mut S,
    noise: &mut HandshakeState,
) -> Result<(), LinkError> {
    let size = usize::from(stream.read_u16().await?);
    let mut wire = [0u8; MAX_MESSAGE];
    let message = wire.get_mut(..size).ok_or(snow::Error::Input)?;
    stream.read_exact(message).await?;
    noise.read_message(message, &mut [0u8; MAX_MESSAGE])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use tokio::io::duplex;

    use super::*;

    #[tokio::test]
    async fn both_sides_learn_who_the_other_is() {
        let (teacher, student) = (Identity::generate().unwrap(), Identity::generate().unwrap());
        let (a, b) = duplex(1024);
        let (dialled, answered) = tokio::join!(connect(a, &teacher, None), accept(b, &student));
        let (dialled, answered) = (dialled.unwrap(), answered.unwrap());
        assert_eq!(dialled.peer(), student.public());
        assert_eq!(answered.peer(), teacher.public());
        assert_eq!(dialled.binding(), answered.binding());
    }

    #[tokio::test]
    async fn every_connection_has_its_own_binding() {
        let (teacher, student) = (Identity::generate().unwrap(), Identity::generate().unwrap());
        let mut bindings = Vec::new();
        for _ in 0..2 {
            let (a, b) = duplex(1024);
            let (dialled, _) = tokio::join!(connect(a, &teacher, None), accept(b, &student));
            bindings.push(*dialled.unwrap().binding());
        }
        assert_ne!(bindings[0], bindings[1]);
    }

    #[tokio::test]
    async fn an_impostor_is_refused_and_never_learns_who_called() {
        let me = Identity::generate().unwrap();
        let impostor = Identity::generate().unwrap();
        let real = Identity::generate().unwrap().public();
        let (a, b) = duplex(1024);
        let (dialled, answered) = tokio::join!(connect(a, &me, Some(&real)), accept(b, &impostor));
        assert!(matches!(dialled, Err(LinkError::WrongPeer)));
        assert!(matches!(answered, Err(LinkError::Io(_))), "{answered:?}");
    }

    #[tokio::test]
    async fn garbage_and_oversized_messages_are_refused() {
        let me = Identity::generate().unwrap();
        for bytes in [&[0u8, 32][..], &[0xFF, 0xFF], b"GET / HTTP/1.1\r\n\r\n"] {
            let (mut a, b) = duplex(1024);
            a.write_all(bytes).await.unwrap();
            drop(a);
            assert!(accept(b, &me).await.is_err());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_caller_is_dropped() {
        let me = Identity::generate().unwrap();
        let (_held_open, b) = duplex(1024);
        assert!(matches!(accept(b, &me).await, Err(LinkError::TimedOut)));
    }
}
