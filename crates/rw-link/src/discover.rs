//! Finds enrolled PCs on the network.
//!
//! The console asks "is anyone here enrolled with this key?" and only PCs that
//! are answer. Everyone else stays silent, so the question doesn't reveal which
//! PCs run Roomwright. An answer proves nothing: it only says where to connect,
//! and the encrypted link then checks who is really there.

use std::{
    collections::BTreeMap,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};

use rw_proto::PublicKey;
use tokio::{
    net::UdpSocket,
    time::{Instant, sleep, timeout_at},
};

use crate::LinkError;

const QUESTION: &[u8; 8] = b"RWFIND01";
const ANSWER: &[u8; 8] = b"RWHERE01";
/// Questions are padded to this. Answers are never longer, so nobody can use a
/// PC to multiply traffic aimed at someone else.
const QUESTION_LEN: usize = 128;
const LONGEST_NAME: usize = 64;
/// The most addresses one search covers, which is a /20 network.
const MOST_ADDRESSES: u32 = 4096;
const PAUSE_BETWEEN_ANSWERS: Duration = Duration::from_millis(20);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundPc {
    pub name: String,
    pub address: SocketAddr,
}

/// Answers questions from consoles that `knows` accepts, until dropped.
pub async fn answer(
    socket: UdpSocket,
    name: String,
    port: u16,
    knows: impl Fn(&PublicKey) -> bool,
) {
    let mut end = name.len().min(LONGEST_NAME);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let mut buffer = [0; QUESTION_LEN + 1];
    loop {
        let (length, from) = match socket.recv_from(&mut buffer).await {
            Ok(received) => received,
            // Windows reports here that an earlier answer could not be delivered.
            Err(error) if error.kind() == io::ErrorKind::ConnectionReset => continue,
            Err(error) => {
                tracing::warn!(%error, "this PC can't be found by searching right now");
                sleep(Duration::from_secs(5)).await;
                continue;
            }
        };
        let Some((nonce, console)) = read_question(&buffer[..length]) else {
            continue;
        };
        if !knows(&console) {
            continue;
        }
        let mut reply = Vec::with_capacity(QUESTION_LEN);
        reply.extend_from_slice(ANSWER);
        reply.extend_from_slice(&nonce);
        reply.extend_from_slice(&port.to_be_bytes());
        reply.extend_from_slice(&name.as_bytes()[..end]);
        let _ = socket.send_to(&reply, from).await;
        sleep(PAUSE_BETWEEN_ANSWERS).await;
    }
}

fn read_question(bytes: &[u8]) -> Option<([u8; 16], PublicKey)> {
    let rest = bytes.strip_prefix(QUESTION).filter(|_| bytes.len() == QUESTION_LEN)?;
    let (nonce, rest) = rest.split_first_chunk::<16>()?;
    let (key, _) = rest.split_first_chunk::<32>()?;
    Some((*nonce, PublicKey(*key)))
}

/// Asks every target and collects answers for `wait`. A target can be one PC or
/// the broadcast address of a network.
pub async fn search(
    console: &PublicKey,
    targets: &[SocketAddr],
    wait: Duration,
) -> Result<Vec<FoundPc>, LinkError> {
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|_| LinkError::NoRandomness)?;
    let mut question = Vec::with_capacity(QUESTION_LEN);
    question.extend_from_slice(QUESTION);
    question.extend_from_slice(&nonce);
    question.extend_from_slice(&console.0);
    question.resize(QUESTION_LEN, 0);

    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    socket.set_broadcast(true)?;
    let ask = async {
        // Twice, because these packets may get lost.
        for _ in 0..2 {
            for (count, target) in targets.iter().enumerate() {
                let _ = socket.send_to(&question, target).await;
                if count % 64 == 63 {
                    sleep(Duration::from_millis(5)).await;
                }
            }
            sleep(wait / 4).await;
        }
    };
    let listen = async {
        let end = Instant::now() + wait;
        let mut found = BTreeMap::new();
        let mut buffer = [0; QUESTION_LEN + 1];
        while let Ok(received) = timeout_at(end, socket.recv_from(&mut buffer)).await {
            let Ok((length, from)) = received else {
                continue;
            };
            if let Some((port, name)) = read_answer(&buffer[..length], &nonce) {
                let address = SocketAddr::new(from.ip(), port);
                found.insert(address, FoundPc { name, address });
            }
        }
        found.into_values().collect()
    };
    let ((), found) = tokio::join!(ask, listen);
    Ok(found)
}

fn read_answer(bytes: &[u8], nonce: &[u8; 16]) -> Option<(u16, String)> {
    let rest = bytes.strip_prefix(ANSWER)?.strip_prefix(nonce)?;
    let (port, name) = rest.split_first_chunk::<2>()?;
    let name: String = String::from_utf8_lossy(name)
        .chars()
        .filter(|letter| !letter.is_control())
        .take(LONGEST_NAME)
        .collect();
    let port = u16::from_be_bytes(*port);
    (port != 0 && !name.trim().is_empty()).then_some((port, name))
}

/// Reads "10.0.4.0/24" or "10.0.4.10 - 10.0.4.60". `None` if it is neither, or
/// covers more than 4096 addresses.
pub fn parse_range(text: &str) -> Option<Vec<IpAddr>> {
    let (first, last) = if let Some((address, prefix)) = text.split_once('/') {
        let address: Ipv4Addr = address.trim().parse().ok()?;
        let prefix: u32 = prefix.trim().parse().ok().filter(|prefix| *prefix <= 32)?;
        let hosts = u32::MAX.checked_shr(prefix).unwrap_or(0);
        let network = u32::from(address) & !hosts;
        // The outermost two are the network itself and its broadcast address.
        if hosts > 1 { (network + 1, network + hosts - 1) } else { (network, network + hosts) }
    } else {
        let (first, last) = text.split_once('-')?;
        let number = |text: &str| text.trim().parse::<Ipv4Addr>().ok().map(u32::from);
        (number(first)?, number(last)?)
    };
    let count = last.checked_sub(first)?;
    (count < MOST_ADDRESSES)
        .then(|| (first..=last).map(|address| Ipv4Addr::from(address).into()).collect())
}
