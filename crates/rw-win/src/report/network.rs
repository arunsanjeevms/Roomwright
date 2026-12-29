//! How this PC is connected, and what it knows about the networks around it.

use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

use rw_proto::{Connection, ConnectionKind, HardwareAddress, KnownNetwork, Neighbour};
use windows::Win32::{
    Foundation::SYSTEMTIME,
    NetworkManagement::{
        IpHelper::{
            FreeMibTable, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST,
            GAA_FLAG_SKIP_MULTICAST, GetIpNetTable2, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211,
            IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, IP_ADAPTER_ADDRESSES_LH,
            IP_ADAPTER_DHCP_ENABLED, MIB_IPNET_ROW2,
        },
        Ndis::IfOperStatusUp,
    },
    Networking::WinSock::{
        AF_INET, AF_INET6, AF_UNSPEC, NlnsDelay, NlnsProbe, NlnsReachable, NlnsStale, SOCKADDR_IN,
        SOCKADDR_IN6, SOCKET_ADDRESS,
    },
};

use super::day_of;
use crate::{
    Doing, WinError,
    hardware::tidy,
    network::adapters,
    registry::{Key, Root, Value},
};

const NETWORKS: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\NetworkList\Profiles";

/// Cards and programs that carry a network, those that are up first.
pub(super) fn connections() -> Result<Vec<Connection>, WinError> {
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_INCLUDE_GATEWAYS;
    let list = adapters(AF_UNSPEC, flags)?;
    let mut found = Vec::new();
    let mut adapter = list.first().map_or(std::ptr::null(), std::ptr::from_ref);
    // SAFETY: Windows links the records, which are all in `list`, and ends with a null
    // pointer.
    while let Some(record) = unsafe { adapter.as_ref() } {
        adapter = record.Next;
        // SAFETY: Windows filled the record in.
        found.extend(unsafe { connection(record) });
    }
    found.sort_by_cached_key(|connection| (!connection.is_up, connection.name.to_lowercase()));
    Ok(found)
}

/// # Safety
/// The record must be one that Windows filled in, with everything that it points to.
unsafe fn connection(record: &IP_ADAPTER_ADDRESSES_LH) -> Option<Connection> {
    // SAFETY: the caller sees to the record. Texts and lists in it end with a zero or a
    // null pointer.
    unsafe {
        let name = record.FriendlyName.to_string().unwrap_or_default();
        let is_up = record.OperStatus == IfOperStatusUp;
        // Windows keeps a few for itself, and hides them under such names.
        let is_hidden = !is_up && name.contains('*');
        if is_hidden || matches!(record.IfType, IF_TYPE_SOFTWARE_LOOPBACK | IF_TYPE_TUNNEL) {
            return None;
        }
        let mut addresses = Vec::new();
        let mut next = record.FirstUnicastAddress.cast_const();
        while let Some(entry) = next.as_ref() {
            next = entry.Next;
            if let Some(address) = address_in(&entry.Address) {
                addresses.push(format!("{address}/{}", entry.OnLinkPrefixLength));
            }
        }
        let (mut gateways, mut name_servers) = (Vec::new(), Vec::new());
        let mut next = record.FirstGatewayAddress.cast_const();
        while let Some(entry) = next.as_ref() {
            next = entry.Next;
            gateways.extend(address_in(&entry.Address).map(|address| address.to_string()));
        }
        let mut next = record.FirstDnsServerAddress.cast_const();
        while let Some(entry) = next.as_ref() {
            next = entry.Next;
            name_servers.extend(address_in(&entry.Address).map(|address| address.to_string()));
        }
        let speed = record.TransmitLinkSpeed;
        Some(Connection {
            name,
            device: tidy(&record.Description.to_string().unwrap_or_default()).unwrap_or_default(),
            kind: match record.IfType {
                IF_TYPE_ETHERNET_CSMACD => ConnectionKind::Cable,
                IF_TYPE_IEEE80211 => ConnectionKind::Wireless,
                _ => ConnectionKind::Other,
            },
            hardware: (record.PhysicalAddressLength == 6)
                .then(|| HardwareAddress(std::array::from_fn(|i| record.PhysicalAddress[i]))),
            is_up,
            speed: (is_up && !matches!(speed, 0 | u64::MAX)).then_some(speed),
            addresses,
            gateways,
            name_servers,
            automatic: record.Anonymous2.Flags & IP_ADAPTER_DHCP_ENABLED != 0,
        })
    }
}

/// `None` for addresses that every PC gives itself, and which say nothing.
///
/// # Safety
/// The address must be null or one that Windows filled in.
unsafe fn address_in(address: &SOCKET_ADDRESS) -> Option<IpAddr> {
    // SAFETY: the family says which kind of address it is.
    let address = unsafe {
        match address.lpSockaddr.as_ref()?.sa_family {
            AF_INET => {
                let raw = (*address.lpSockaddr.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr;
                IpAddr::V4(Ipv4Addr::from(raw.to_ne_bytes()))
            }
            AF_INET6 => {
                let raw = (*address.lpSockaddr.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte;
                IpAddr::V6(Ipv6Addr::from(raw))
            }
            _ => return None,
        }
    };
    is_telling(address).then_some(address)
}

fn is_telling(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => !address.is_link_local() && !address.is_unspecified(),
        IpAddr::V6(address) => {
            // Windows fills in the second kind where nobody has named a server.
            let is_old_site = address.segments()[0] & 0xFFC0 == 0xFEC0;
            !address.is_unicast_link_local() && !is_old_site && !address.is_unspecified()
        }
    }
}

/// The names of wireless networks that this PC has been in, the latest first. The
/// passwords are somewhere else, and nothing here goes there.
pub(super) fn wireless() -> Result<Vec<KnownNetwork>, WinError> {
    let Some(list) = Key::open(Root::Machine, NETWORKS)? else { return Ok(Vec::new()) };
    let mut latest: BTreeMap<String, Option<rw_proto::Day>> = BTreeMap::new();
    for profile in list.keys()? {
        let Some(key) = Key::open(Root::Machine, &format!(r"{NETWORKS}\{profile}"))? else {
            continue;
        };
        if key.get("NameType")? != Some(Value::Number(IF_TYPE_IEEE80211)) {
            continue;
        }
        let name = key.get("ProfileName")?.and_then(Value::into_text);
        if let Some(name) = name.and_then(|name| tidy(&name)) {
            let day = key.get("DateLastConnected")?.and_then(|value| day_in(&value));
            let known = latest.entry(name).or_default();
            *known = (*known).max(day);
        }
    }
    let mut networks: Vec<_> =
        latest.into_iter().map(|(name, last_used)| KnownNetwork { name, last_used }).collect();
    networks.sort_by_key(|network| std::cmp::Reverse(network.last_used));
    Ok(networks)
}

fn day_in(value: &Value) -> Option<rw_proto::Day> {
    let Value::Other { bytes, .. } = value else { return None };
    let words: Vec<u16> =
        bytes.as_chunks().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let [year, month, _, day, ..] = words[..] else { return None };
    day_of(&SYSTEMTIME { wYear: year, wMonth: month, wDay: day, ..SYSTEMTIME::default() })
}

/// What Windows itself remembers having talked to in the same network. Nobody is asked.
pub(super) fn neighbours() -> Result<Vec<Neighbour>, WinError> {
    let mut table = std::ptr::null_mut();
    // SAFETY: Windows makes the table, which has as many rows as it says. It is given
    // back after everything has been copied.
    unsafe {
        GetIpNetTable2(AF_INET, &mut table).ok().doing("listing what is in the network")?;
        let Some(entries) = table.as_ref() else { return Ok(Vec::new()) };
        let rows = std::slice::from_raw_parts(
            (&raw const (*table).Table).cast::<MIB_IPNET_ROW2>(),
            entries.NumEntries as usize,
        );
        let found: BTreeMap<_, _> = rows.iter().filter_map(|row| neighbour(row)).collect();
        FreeMibTable(table.cast());
        let found = found.into_iter();
        Ok(found.map(|(at, hardware)| Neighbour { address: at.to_string(), hardware }).collect())
    }
}

/// # Safety
/// The row must hold an IPv4 address.
unsafe fn neighbour(row: &MIB_IPNET_ROW2) -> Option<(Ipv4Addr, HardwareAddress)> {
    // SAFETY: the caller sees to it.
    let raw = unsafe { row.Address.Ipv4.sin_addr.S_un.S_addr };
    let address = Ipv4Addr::from(raw.to_ne_bytes());
    let hardware = HardwareAddress(std::array::from_fn(|i| row.PhysicalAddress[i]));
    let was_there = [NlnsReachable, NlnsStale, NlnsDelay, NlnsProbe].contains(&row.State);
    // An odd first byte means that it reaches several at once.
    let is_one = row.PhysicalAddressLength == 6 && hardware.0[0] & 1 == 0 && hardware.0 != [0; 6];
    (was_there && is_one && !address.is_loopback()).then_some((address, hardware))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_that_say_something_are_told() {
        for (text, tells) in [
            ("10.0.4.21", true),
            ("169.254.7.1", false),
            ("0.0.0.0", false),
            ("2001:db8::7", true),
            ("fd12:3456::1", true),
            ("fe80::1", false),
            ("fec0:0:0:ffff::1", false),
        ] {
            assert_eq!(is_telling(text.parse().unwrap()), tells, "{text}");
        }
    }

    #[test]
    fn the_day_of_a_network_is_read() {
        let words: [u16; 8] = [2026, 12, 2, 29, 8, 15, 0, 0];
        let bytes = words.into_iter().flat_map(u16::to_le_bytes).collect();
        assert_eq!(day_in(&Value::Other { kind: 3, bytes }), Some((2026, 12, 29)));
        assert_eq!(day_in(&Value::Other { kind: 3, bytes: vec![1, 2] }), None);
        assert_eq!(day_in(&Value::Number(1)), None);
    }

    /// This looks at the PC that runs the test. It says nothing about what it finds.
    #[test]
    fn everything_about_the_network_can_be_read() {
        let connections = connections().unwrap();
        assert!(connections.iter().all(|connection| !connection.name.is_empty()));
        // The address by which others reach this PC is among them.
        for local in crate::network::local_addresses().unwrap() {
            let address = format!("{}/{}", local.address, local.prefix);
            let is_told = !is_telling(IpAddr::V4(local.address))
                || connections.iter().any(|connection| connection.addresses.contains(&address));
            assert!(is_told, "an address is missing");
        }
        match wireless() {
            Ok(networks) => assert!(networks.iter().all(|network| !network.name.is_empty())),
            // Windows doesn't tell everybody where a PC has been.
            Err(error) => assert!(!crate::accounts::is_elevated(), "{error}"),
        }
        assert!(neighbours().unwrap().iter().all(|one| one.hardware.0 != [0; 6]));
    }
}
