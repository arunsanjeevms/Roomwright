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

#[cfg(test)]
mod tests {
    use super::*;

    const CONSOLE: PublicKey = PublicKey([7; 32]);
    const SHORT: Duration = Duration::from_millis(300);

    async fn pc(name: &str, port: u16, enrolled_with: PublicKey) -> SocketAddr {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = socket.local_addr().unwrap();
        tokio::spawn(answer(socket, name.to_owned(), port, move |key| *key == enrolled_with));
        address
    }

    #[tokio::test]
    async fn only_pcs_enrolled_with_this_console_answer() {
        let targets = [
            pc("LAB-01", 47800, CONSOLE).await,
            pc("LAB-02", 47801, PublicKey([8; 32])).await,
            pc(&"é".repeat(60), 47802, CONSOLE).await,
        ];
        let found = search(&CONSOLE, &targets, SHORT).await.unwrap();
        let seen: Vec<_> = found.iter().map(|pc| (pc.name.clone(), pc.address.port())).collect();
        assert_eq!(seen, [("LAB-01".to_owned(), 47800), ("é".repeat(32), 47802)]);
    }

    #[tokio::test]
    async fn malformed_questions_get_no_answer() {
        let target = pc("LAB-01", 47800, CONSOLE).await;
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let mut good = [0; QUESTION_LEN];
        good[..8].copy_from_slice(QUESTION);
        good[24..56].copy_from_slice(&CONSOLE.0);
        let mut wrong = good;
        wrong[0] = b'X';
        let (short, long) = (good[..60].to_vec(), [&good[..], &[0]].concat());
        for bytes in [&short[..], &long, &wrong, &[]] {
            socket.send_to(bytes, target).await.unwrap();
        }
        let mut buffer = [0; 200];
        let end = Instant::now() + SHORT;
        assert!(timeout_at(end, socket.recv_from(&mut buffer)).await.is_err());

        // The same question in the right form does get one, no longer than itself.
        socket.send_to(&good, target).await.unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        let (length, _) = timeout_at(end, socket.recv_from(&mut buffer)).await.unwrap().unwrap();
        assert!(length <= QUESTION_LEN);
    }

    #[test]
    fn answers_to_another_question_are_ignored() {
        let mut bytes = [&ANSWER[..], &[1; 16], &47800u16.to_be_bytes(), b"LAB-\x0701"].concat();
        assert_eq!(read_answer(&bytes, &[1; 16]), Some((47800, "LAB-01".into())));
        assert_eq!(read_answer(&bytes, &[2; 16]), None);
        bytes.truncate(26);
        assert_eq!(read_answer(&bytes, &[1; 16]), None, "a PC without a name");
    }

    #[test]
    fn ranges_leave_out_the_network_and_broadcast_addresses() {
        let range = |text| parse_range(text).map(|all| (all.len(), all[0].to_string()));
        assert_eq!(range("10.0.4.77/24"), Some((254, "10.0.4.1".into())));
        assert_eq!(range("10.0.4.77/32"), Some((1, "10.0.4.77".into())));
        assert_eq!(range("10.0.4.10 - 10.0.4.12"), Some((3, "10.0.4.10".into())));
        assert_eq!(range("10.0.0.0/20").unwrap().0, 4094);
        for wrong in ["10.0.0.0/8", "10.0.4.9-10.0.4.1", "LAB-07", "10.0.4.1", "10.0.4.1/33", ""] {
            assert_eq!(range(wrong), None, "{wrong}");
        }
    }
}
