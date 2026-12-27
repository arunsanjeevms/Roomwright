//! This PC's network connections.

use std::net::Ipv4Addr;

use windows::Win32::{
    Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, ERROR_SUCCESS, WIN32_ERROR},
    NetworkManagement::{
        IpHelper::{
            GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
            GetAdaptersAddresses, IF_TYPE_SOFTWARE_LOOPBACK, IP_ADAPTER_ADDRESSES_LH,
        },
        Ndis::IfOperStatusUp,
    },
    Networking::WinSock::{AF_INET, SOCKADDR_IN},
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
    /// Reaches every PC on this network at once.
    pub fn broadcast(&self) -> Ipv4Addr {
        let hosts = u32::MAX.checked_shr(u32::from(self.prefix)).unwrap_or(0);
        Ipv4Addr::from(u32::from(self.address) | hosts)
    }
}

/// Addresses of connections that are up, without the loopback.
pub fn local_addresses() -> Result<Vec<LocalAddress>, WinError> {
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 * 1024u32;
    loop {
        // Whole records keep the buffer aligned.
        let count = (size as usize).div_ceil(size_of::<IP_ADAPTER_ADDRESSES_LH>());
        let mut buffer = vec![IP_ADAPTER_ADDRESSES_LH::default(); count];
        size = (count * size_of::<IP_ADAPTER_ADDRESSES_LH>()) as u32;
        let first = buffer.as_mut_ptr();
        // SAFETY: `size` is the size of `buffer` in bytes.
        let result = unsafe {
            GetAdaptersAddresses(u32::from(AF_INET.0), flags, None, Some(first), &mut size)
        };
        match WIN32_ERROR(result) {
            // SAFETY: the call filled `buffer`, which stays alive.
            ERROR_SUCCESS => return Ok(unsafe { read(first) }),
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
