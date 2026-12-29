//! Waking PCs that are switched off.
//!
//! The network card of a sleeping PC listens for its own number, sixteen times in
//! a row, inside any packet. Nothing answers, so a PC that comes back is the only
//! sign that it worked.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};

use rw_proto::HardwareAddress;
use tokio::{
    net::{UdpSocket, lookup_host},
    time::timeout,
};

/// Where such packets are usually sent. Any port would do.
const PORT: u16 = 9;
/// Packets get lost, and nobody would know.
const ROUNDS: usize = 3;
const PAUSE: Duration = Duration::from_millis(60);
const NAME_LIMIT: Duration = Duration::from_secs(2);
/// A PC that is still shutting down hears nothing, and some take a while. So it is
/// called again after each of these pauses until it is back.
pub(crate) const AGAIN: [Duration; 6] = [
    Duration::from_secs(2),
    Duration::from_secs(3),
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(20),
    Duration::from_secs(20),
];

fn packet(card: &HardwareAddress) -> [u8; 102] {
    let mut packet = [0xff; 102];
    for copy in packet[6..].chunks_exact_mut(6) {
        copy.copy_from_slice(&card.0);
    }
    packet
}

/// Everywhere a PC might hear it: at the address it had last, and in the network
/// around that. Many routers only let the first through.
async fn around(address: &str) -> Vec<SocketAddr> {
    let Ok(Ok(found)) = timeout(NAME_LIMIT, lookup_host(address)).await else {
        return Vec::new();
    };
    let mut targets = Vec::new();
    for at in found {
        targets.extend([at, SocketAddr::new(at.ip(), PORT)]);
        if let IpAddr::V4(ip) = at.ip()
            && !ip.is_loopback()
        {
            let [a, b, c, _] = ip.octets();
            targets.push(SocketAddr::from((Ipv4Addr::new(a, b, c, 255), PORT)));
        }
    }
    targets
}

/// Wakes one PC by its cards. `nearby` are the broadcast addresses of the networks
/// that this PC is in.
pub(crate) async fn wake(
    cards: &[HardwareAddress],
    address: Option<&str>,
    nearby: &[IpAddr],
) -> io::Result<()> {
    let mut targets: Vec<SocketAddr> =
        nearby.iter().map(|network| SocketAddr::new(*network, PORT)).collect();
    if let Some(address) = address {
        targets.extend(around(address).await);
    }
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    socket.set_broadcast(true)?;
    let mut result = Err(io::Error::other("there is no network to send it to"));
    for round in 0..ROUNDS {
        if round > 0 {
            tokio::time::sleep(PAUSE).await;
        }
        for card in cards {
            let packet = packet(card);
            // One network may be gone while another still works.
            for target in targets.iter().filter(|target| target.is_ipv4()) {
                match socket.send_to(&packet, target).await {
                    Ok(_) => result = Ok(()),
                    Err(error) if result.is_err() => result = Err(error),
                    Err(_) => {}
                }
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_hears_its_number_sixteen_times() {
        let packet = packet(&HardwareAddress([1, 2, 3, 4, 5, 6]));
        assert_eq!(packet[..6], [0xff; 6]);
        assert_eq!(
            packet[6..].chunks_exact(6).filter(|copy| **copy == [1, 2, 3, 4, 5, 6]).count(),
            16
        );
    }

    #[tokio::test]
    async fn the_packet_goes_where_the_pc_was_last() {
        let pc = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = pc.local_addr().unwrap().to_string();
        let card = HardwareAddress([2, 0, 0, 0, 0, 7]);
        wake(&[card], Some(&address), &[]).await.unwrap();
        let mut heard = [0; 200];
        let length = timeout(NAME_LIMIT, pc.recv(&mut heard)).await.unwrap().unwrap();
        assert_eq!(heard[..length], packet(&card));

        assert!(wake(&[card], None, &[]).await.is_err());
    }
}
