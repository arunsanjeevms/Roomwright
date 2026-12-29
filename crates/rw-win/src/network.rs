//! This PC's network connections.

use std::net::Ipv4Addr;

use windows::Win32::{
    Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, ERROR_SUCCESS, WIN32_ERROR},
    NetworkManagement::{
        IpHelper::{
            GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
            GET_ADAPTERS_ADDRESSES_FLAGS, GetAdaptersAddresses, IF_TYPE_SOFTWARE_LOOPBACK,
            IP_ADAPTER_ADDRESSES_LH,
        },
        Ndis::IfOperStatusUp,
    },
    Networking::WinSock::{ADDRESS_FAMILY, AF_INET, SOCKADDR_IN},
};

use crate::{Doing, WinError};

/// One IPv4 address of this PC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalAddress {
    pub connection: String,
    pub address: Ipv4Addr,
    /// How many leading bits name the network, such as 24.
    pub prefix: u8,
    /// Needed to wake this PC over the network.
    pub hardware: Option<[u8; 6]>,
}

impl LocalAddress {
    /// The first address of this network, and how many bits name it.
    pub fn network(&self) -> (Ipv4Addr, u8) {
        let hosts = u32::MAX.checked_shr(u32::from(self.prefix)).unwrap_or(0);
        (Ipv4Addr::from(u32::from(self.address) & !hosts), self.prefix)
    }

    /// Reaches every PC on this network at once.
    pub fn broadcast(&self) -> Ipv4Addr {
        let hosts = u32::MAX.checked_shr(u32::from(self.prefix)).unwrap_or(0);
        Ipv4Addr::from(u32::from(self.address) | hosts)
    }
}

/// Addresses of connections that are up, without the loopback.
pub fn local_addresses() -> Result<Vec<LocalAddress>, WinError> {
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let list = adapters(AF_INET, flags)?;
    let first = list.first().map_or(std::ptr::null(), std::ptr::from_ref);
    // SAFETY: Windows filled `list`, which stays alive.
    Ok(unsafe { read(first) })
}

/// What Windows knows about its network connections. The first record starts a linked
/// list, and everything that it leads to is in the same memory.
pub(crate) fn adapters(
    family: ADDRESS_FAMILY,
    flags: GET_ADAPTERS_ADDRESSES_FLAGS,
) -> Result<Vec<IP_ADAPTER_ADDRESSES_LH>, WinError> {
    let mut size = 16 * 1024u32;
    loop {
        // Whole records keep the buffer aligned.
        let count = (size as usize).div_ceil(size_of::<IP_ADAPTER_ADDRESSES_LH>());
        let mut buffer = vec![IP_ADAPTER_ADDRESSES_LH::default(); count];
        size = (count * size_of::<IP_ADAPTER_ADDRESSES_LH>()) as u32;
        let first = buffer.as_mut_ptr();
        // SAFETY: `size` is the size of `buffer` in bytes.
        let result = unsafe {
            GetAdaptersAddresses(u32::from(family.0), flags, None, Some(first), &mut size)
        };
        match WIN32_ERROR(result) {
            ERROR_SUCCESS => return Ok(buffer),
            ERROR_NO_DATA => return Ok(Vec::new()),
            // A connection appeared in between. `size` now says what it takes.
            ERROR_BUFFER_OVERFLOW => {}
            error => {
                return Err(windows::core::Error::from(error.to_hresult()))
                    .doing("listing the network connections");
            }
        }
    }
}

/// # Safety
/// `adapter` must be null or start a list that Windows filled in.
unsafe fn read(mut adapter: *const IP_ADAPTER_ADDRESSES_LH) -> Vec<LocalAddress> {
    let mut found = Vec::new();
    // SAFETY: Windows links the records and ends each list with a null pointer.
    unsafe {
        while let Some(record) = adapter.as_ref() {
            adapter = record.Next;
            if record.IfType == IF_TYPE_SOFTWARE_LOOPBACK || record.OperStatus != IfOperStatusUp {
                continue;
            }
            let hardware = (record.PhysicalAddressLength == 6)
                .then(|| std::array::from_fn(|i| record.PhysicalAddress[i]));
            let connection = record.FriendlyName.to_string().unwrap_or_default();
            let mut unicast = record.FirstUnicastAddress.cast_const();
            while let Some(entry) = unicast.as_ref() {
                unicast = entry.Next;
                let socket = entry.Address.lpSockaddr;
                if socket.is_null() || (*socket).sa_family != AF_INET {
                    continue;
                }
                let raw = (*socket.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr;
                found.push(LocalAddress {
                    connection: connection.clone(),
                    address: Ipv4Addr::from(raw.to_ne_bytes()),
                    prefix: entry.OnLinkPrefixLength,
                    hardware,
                });
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broadcast_addresses_cover_the_whole_network() {
        let broadcast = |address: [u8; 4], prefix| {
            let address = address.into();
            LocalAddress { connection: String::new(), address, prefix, hardware: None }.broadcast()
        };
        assert_eq!(broadcast([10, 0, 4, 17], 24), Ipv4Addr::new(10, 0, 4, 255));
        assert_eq!(broadcast([172, 16, 5, 9], 20), Ipv4Addr::new(172, 16, 15, 255));
        assert_eq!(broadcast([10, 0, 0, 1], 32), Ipv4Addr::new(10, 0, 0, 1));
        assert_eq!(broadcast([10, 0, 0, 1], 0), Ipv4Addr::BROADCAST);
        let address = Ipv4Addr::new(172, 16, 21, 9);
        let local = LocalAddress { connection: String::new(), address, prefix: 20, hardware: None };
        assert_eq!(local.network(), (Ipv4Addr::new(172, 16, 16, 0), 20));
    }

    #[test]
    fn listed_addresses_are_usable() {
        for local in local_addresses().unwrap() {
            assert!(!local.address.is_loopback() && !local.address.is_unspecified());
            assert!(local.prefix <= 32);
        }
    }
}
