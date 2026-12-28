//! Keeps this PC off the internet while the local network goes on.

use std::{
    net::{Ipv4Addr, Ipv6Addr},
    path::Path,
    ptr::null_mut,
};

use windows::{
    Win32::{
        Foundation::{HANDLE, WIN32_ERROR},
        NetworkManagement::WindowsFilteringPlatform::{
            FWP_ACTION_BLOCK, FWP_ACTION_PERMIT, FWP_ACTION_TYPE, FWP_BYTE_BLOB,
            FWP_BYTE_BLOB_TYPE, FWP_CONDITION_VALUE0, FWP_CONDITION_VALUE0_0, FWP_MATCH_EQUAL,
            FWP_UINT8, FWP_V4_ADDR_AND_MASK, FWP_V4_ADDR_MASK, FWP_V6_ADDR_AND_MASK,
            FWP_V6_ADDR_MASK, FWP_VALUE0, FWP_VALUE0_0, FWPM_ACTION0, FWPM_CONDITION_ALE_APP_ID,
            FWPM_CONDITION_IP_REMOTE_ADDRESS, FWPM_DISPLAY_DATA0, FWPM_FILTER_CONDITION0,
            FWPM_FILTER0, FWPM_LAYER_ALE_AUTH_CONNECT_V4, FWPM_LAYER_ALE_AUTH_CONNECT_V6,
            FWPM_SESSION_FLAG_DYNAMIC, FWPM_SESSION0, FWPM_SUBLAYER0, FwpmEngineClose0,
            FwpmEngineOpen0, FwpmFilterAdd0, FwpmFreeMemory0, FwpmGetAppIdFromFileName0,
            FwpmSubLayerAdd0, FwpmTransactionAbort0, FwpmTransactionBegin0, FwpmTransactionCommit0,
        },
        System::Rpc::RPC_C_AUTHN_WINNT,
    },
    core::{GUID, HRESULT, PCWSTR, PWSTR},
};

use crate::{Doing, WinError, network::LocalAddress, wide};

/// Networks that no address on the internet belongs to: at home and at school, in a
/// VPN, and whatever reaches everyone nearby at once.
const NEARBY: [(Ipv4Addr, u8); 8] = [
    (Ipv4Addr::new(10, 0, 0, 0), 8),
    (Ipv4Addr::new(100, 64, 0, 0), 10),
    (Ipv4Addr::LOCALHOST, 8),
    (Ipv4Addr::new(169, 254, 0, 0), 16),
    (Ipv4Addr::new(172, 16, 0, 0), 12),
    (Ipv4Addr::new(192, 168, 0, 0), 16),
    (Ipv4Addr::new(224, 0, 0, 0), 4),
    (Ipv4Addr::BROADCAST, 32),
];
const NEARBY_V6: [(Ipv6Addr, u8); 4] = [
    (Ipv6Addr::LOCALHOST, 128),
    (Ipv6Addr::new(0xfc00, 0, 0, 0, 0, 0, 0, 0), 7),
    (Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0), 10),
    (Ipv6Addr::new(0xff00, 0, 0, 0, 0, 0, 0, 0), 8),
];

/// Ours alone, so that nothing we add gets mixed up with the firewall's own rules.
const SUBLAYER: GUID = GUID::from_u128(0x6d3c_1c58_52b0_4c0e_9d53_8d0a_7e61_b4f2);
const NAME: &str = "Roomwright: internet turned off";
/// Another program may be changing the firewall just now.
const WAIT_MS: u32 = 5_000;

/// Every network that stays within reach: those that are never on the internet, and
/// the ones that this PC is in itself.
pub fn within_reach(own: &[LocalAddress]) -> Vec<(Ipv4Addr, u8)> {
    let own = own.iter().filter(|local| local.prefix > 0).map(LocalAddress::network);
    let mut reach = NEARBY.to_vec();
    for network in own {
        if !reach.iter().any(|(start, prefix)| covers(*start, *prefix, network.0)) {
            reach.push(network);
        }
    }
    reach
}

fn covers(start: Ipv4Addr, prefix: u8, address: Ipv4Addr) -> bool {
    u32::from(address) & mask(prefix) == u32::from(start) & mask(prefix)
}

fn mask(prefix: u8) -> u32 {
    !u32::MAX.checked_shr(u32::from(prefix)).unwrap_or(0)
}

/// As long as this is held, no program reaches anything outside these networks,
/// except `except`. Windows takes that back by itself when this program ends.
pub struct Cut {
    _engine: Engine,
}

impl Cut {
    /// Only an administrator or a service can do this.
    pub fn start(within_reach: &[(Ipv4Addr, u8)], except: &Path) -> Result<Self, WinError> {
        let start = || -> windows::core::Result<Self> {
            let engine = Engine::open()?;
            engine.add_all(within_reach, except, true)?;
            Ok(Self { _engine: engine })
        };
        start().doing("turning the internet off")
    }
}

/// The part of Windows that lets connections through or not. Everything that was
/// added goes with this.
struct Engine(HANDLE);

// SAFETY: such a handle belongs to the program and not to one of its threads.
unsafe impl Send for Engine {}

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and open.
        unsafe { FwpmEngineClose0(self.0) };
    }
}

/// These functions return either an error of Windows, or one of their own.
fn check(result: u32) -> windows::core::Result<()> {
    match result {
        0 => Ok(()),
        own if own & 0x8000_0000 != 0 => {
            Err(windows::core::Error::from_hresult(HRESULT(own.cast_signed())))
        }
        code => Err(WIN32_ERROR(code).into()),
    }
}

impl Engine {
    fn open() -> windows::core::Result<Self> {
        let mut name = wide(NAME);
        let session = FWPM_SESSION0 {
            displayData: FWPM_DISPLAY_DATA0 {
                name: PWSTR(name.as_mut_ptr()),
                ..Default::default()
            },
            // Everything goes when this program ends, whatever the reason.
            flags: FWPM_SESSION_FLAG_DYNAMIC,
            txnWaitTimeoutInMSec: WAIT_MS,
            ..Default::default()
        };
        let mut engine = HANDLE::default();
        let how = RPC_C_AUTHN_WINNT;
        // SAFETY: `session` and the name in it outlive the call.
        check(unsafe { FwpmEngineOpen0(PCWSTR::null(), how, None, Some(&session), &mut engine) })?;
        Ok(Self(engine))
    }

    /// Adds everything at once, or nothing. Unless it is `for_real`, it only tries.
    fn add_all(
        &self,
        within_reach: &[(Ipv4Addr, u8)],
        except: &Path,
        for_real: bool,
    ) -> windows::core::Result<()> {
        // SAFETY: the handle is open.
        check(unsafe { FwpmTransactionBegin0(self.0, 0) })?;
        let added = self.add(within_reach, except);
        if added.is_ok() && for_real {
            // SAFETY: as above.
            return check(unsafe { FwpmTransactionCommit0(self.0) });
        }
        // SAFETY: as above.
        unsafe { FwpmTransactionAbort0(self.0) };
        added
    }

    fn add(&self, within_reach: &[(Ipv4Addr, u8)], except: &Path) -> windows::core::Result<()> {
        let mut name = wide(NAME);
        let sublayer = FWPM_SUBLAYER0 {
            subLayerKey: SUBLAYER,
            displayData: FWPM_DISPLAY_DATA0 {
                name: PWSTR(name.as_mut_ptr()),
                ..Default::default()
            },
            weight: u16::MAX,
            ..Default::default()
        };
        // SAFETY: the handle is open, and `sublayer` outlives the call.
        check(unsafe { FwpmSubLayerAdd0(self.0, &sublayer, None) })?;

        let mut networks: Vec<_> = within_reach
            .iter()
            .map(|(start, prefix)| FWP_V4_ADDR_AND_MASK {
                addr: u32::from(*start) & mask(*prefix),
                mask: mask(*prefix),
            })
            .collect();
        let mut conditions: Vec<_> = networks
            .iter_mut()
            .map(|network| {
                let network = FWP_CONDITION_VALUE0_0 { v4AddrMask: network };
                is(FWPM_CONDITION_IP_REMOTE_ADDRESS, FWP_V4_ADDR_MASK, network)
            })
            .collect();
        let mut networks = NEARBY_V6.map(|(start, prefix)| FWP_V6_ADDR_AND_MASK {
            addr: start.octets(),
            prefixLength: prefix,
        });
        let mut conditions_v6 = networks.each_mut().map(|network| {
            let network = FWP_CONDITION_VALUE0_0 { v6AddrMask: network };
            is(FWPM_CONDITION_IP_REMOTE_ADDRESS, FWP_V6_ADDR_MASK, network)
        });
        let program = Program::find(except)?;
        let id = FWP_CONDITION_VALUE0_0 { byteBlob: program.0 };
        let mut own = [is(FWPM_CONDITION_ALE_APP_ID, FWP_BYTE_BLOB_TYPE, id)];

        let (v4, v6) = (FWPM_LAYER_ALE_AUTH_CONNECT_V4, FWPM_LAYER_ALE_AUTH_CONNECT_V6);
        self.filter(v4, &mut conditions, FWP_ACTION_PERMIT)?;
        self.filter(v6, &mut conditions_v6, FWP_ACTION_PERMIT)?;
        for layer in [v4, v6] {
            self.filter(layer, &mut own, FWP_ACTION_PERMIT)?;
            self.filter(layer, &mut [], FWP_ACTION_BLOCK)?;
        }
        Ok(())
    }

    /// Applies to connections for which one of these holds, or to all of them if there
    /// are none. What lets something through comes before what stops the rest.
    fn filter(
        &self,
        layer: GUID,
        conditions: &mut [FWPM_FILTER_CONDITION0],
        action: FWP_ACTION_TYPE,
    ) -> windows::core::Result<()> {
        let mut name = wide(NAME);
        let weight = if action == FWP_ACTION_PERMIT { 15 } else { 0 };
        let filter = FWPM_FILTER0 {
            displayData: FWPM_DISPLAY_DATA0 {
                name: PWSTR(name.as_mut_ptr()),
                ..Default::default()
            },
            layerKey: layer,
            subLayerKey: SUBLAYER,
            weight: FWP_VALUE0 { r#type: FWP_UINT8, Anonymous: FWP_VALUE0_0 { uint8: weight } },
            numFilterConditions: conditions.len() as u32,
            filterCondition: match conditions {
                [] => null_mut(),
                some => some.as_mut_ptr(),
            },
            action: FWPM_ACTION0 { r#type: action, ..Default::default() },
            ..Default::default()
        };
        // SAFETY: the handle is open. Everything that `filter` points to outlives the
        // call, which copies it.
        check(unsafe { FwpmFilterAdd0(self.0, &filter, None, None) })
    }
}

fn is(
    field: GUID,
    kind: windows::Win32::NetworkManagement::WindowsFilteringPlatform::FWP_DATA_TYPE,
    value: FWP_CONDITION_VALUE0_0,
) -> FWPM_FILTER_CONDITION0 {
    FWPM_FILTER_CONDITION0 {
        fieldKey: field,
        matchType: FWP_MATCH_EQUAL,
        conditionValue: FWP_CONDITION_VALUE0 { r#type: kind, Anonymous: value },
    }
}

/// How this part of Windows names a program.
struct Program(*mut FWP_BYTE_BLOB);

impl Program {
    fn find(file: &Path) -> windows::core::Result<Self> {
        let file = wide(file);
        let mut id = null_mut();
        // SAFETY: the name ends in a zero, and `id` is given back in `drop`.
        check(unsafe { FwpmGetAppIdFromFileName0(PCWSTR(file.as_ptr()), &mut id) })?;
        Ok(Self(id))
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        // SAFETY: Windows made this, and nobody uses it any more.
        unsafe { FwpmFreeMemory0((&raw mut self.0).cast()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::is_elevated;

    fn local(address: [u8; 4], prefix: u8) -> LocalAddress {
        LocalAddress { connection: "Wi-Fi".into(), address: address.into(), prefix, hardware: None }
    }

    #[test]
    fn the_school_stays_within_reach_and_the_internet_doesnt() {
        // Some schools have public addresses in their own rooms.
        let own = [local([10, 1, 2, 3], 16), local([131, 220, 7, 9], 24), local([9, 9, 9, 9], 0)];
        let reach = within_reach(&own);
        assert_eq!(reach.len(), NEARBY.len() + 1);
        let can_reach = |address: &str| {
            let address = address.parse().unwrap();
            reach.iter().any(|(start, prefix)| covers(*start, *prefix, address))
        };
        for address in [
            "10.200.0.1",
            "127.0.0.1",
            "100.101.102.103",
            "172.31.255.1",
            "192.168.178.1",
            "169.254.3.4",
            "239.255.70.77",
            "255.255.255.255",
            "131.220.7.200",
        ] {
            assert!(can_reach(address), "{address}");
        }
        for address in
            ["8.8.8.8", "172.32.0.1", "192.169.0.1", "131.220.8.1", "100.128.0.1", "11.0.0.1"]
        {
            assert!(!can_reach(address), "{address}");
        }
    }

    #[test]
    fn masks_are_as_long_as_they_say() {
        assert_eq!((mask(0), mask(32)), (0, u32::MAX));
        assert_eq!(Ipv4Addr::from(mask(12)), Ipv4Addr::new(255, 240, 0, 0));
    }

    /// Nothing is ever added for real here: this only tries, and most often it may
    /// not even do that.
    #[test]
    fn only_an_administrator_can_turn_it_off() {
        let program = std::env::current_exe().unwrap();
        let engine = Engine::open().unwrap();
        let tried = engine.add_all(&within_reach(&[]), &program, false);
        assert_eq!(tried.is_ok(), is_elevated(), "{tried:?}");
        assert!(Program::find(Path::new(r"C:\nothing\here.exe")).is_err());
    }
}
