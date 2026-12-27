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
