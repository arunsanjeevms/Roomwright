//! The computer itself, and its Windows.

use std::time::{Duration, SystemTime};

use rw_proto::{Computer, Membership, WindowsFacts};
use windows::{
    Win32::{
        NetworkManagement::NetManagement::{
            NERR_Success, NETSETUP_JOIN_STATUS, NetApiBufferFree, NetGetJoinInformation,
            NetSetupDomainName, NetSetupWorkgroupName,
        },
        System::{
            SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount},
        },
    },
    core::PWSTR,
};

use super::{Noting, ms_since_1970};
use crate::{
    Doing, WinError,
    hardware::{firmware, tidy},
    registry::{Key, Root, Value},
    system::computer_name,
};

/// Windows 11 still calls itself Windows 10 in the registry. The builds tell them apart.
const FIRST_WINDOWS_11: u32 = 22_000;

pub(super) fn computer(noting: &mut Noting<'_>) -> Computer {
    let (pc, bios) = firmware::about().unzip();
    if pc.is_none() {
        noting.0.push("what kind of computer it is".to_owned());
    }
    let (model, serial) = pc.map(|pc| (pc.name, pc.serial)).unwrap_or_default();
    let bios = bios.unwrap_or_default();
    let (memory, memory_free) = noting.or_nothing("how much memory it has", memory());
    Computer {
        name: noting.or_nothing("what it is called", computer_name()),
        model,
        serial,
        processor: noting.or_nothing("which processor it has", processor()),
        // SAFETY: only takes a number.
        threads: unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) },
        memory,
        memory_free,
        firmware: bios.name,
        firmware_from: bios.from,
    }
}

fn processor() -> Result<String, WinError> {
    let key = Key::open(Root::Machine, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")?;
    let name = key.map_or(Ok(None), |key| key.get("ProcessorNameString"))?;
    Ok(name.and_then(Value::into_text).and_then(|name| tidy(&name)).unwrap_or_default())
}

fn memory() -> Result<(u64, u64), WinError> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..MEMORYSTATUSEX::default()
    };
    // SAFETY: the record has the size that it claims.
    unsafe { GlobalMemoryStatusEx(&mut status) }.doing("reading how much memory there is")?;
    Ok((status.ullTotalPhys, status.ullAvailPhys))
}

pub(super) fn windows(noting: &mut Noting<'_>) -> WindowsFacts {
    let facts = noting.or_nothing("which Windows it has", version());
    // SAFETY: takes no arguments.
    let running = Duration::from_millis(unsafe { GetTickCount64() });
    let started = SystemTime::now().checked_sub(running).map(ms_since_1970);
    let belongs_to = noting.or_nothing("where it belongs", membership());
    WindowsFacts { started, belongs_to, ..facts }
}

fn version() -> Result<WindowsFacts, WinError> {
    let Some(key) = Key::open(Root::Machine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")?
    else {
        return Ok(WindowsFacts::default());
    };
    let text = |name| -> Result<String, WinError> {
        Ok(key.get(name)?.and_then(Value::into_text).unwrap_or_default())
    };
    let number = |name| -> Result<Option<u32>, WinError> {
        Ok(match key.get(name)? {
            Some(Value::Number(number)) => Some(number),
            _ => None,
        })
    };
    let build = text("CurrentBuild")?;
    Ok(WindowsFacts {
        name: known_as(&text("ProductName")?, &build),
        version: text("DisplayVersion")?,
        build: match number("UBR")? {
            Some(update) => format!("{build}.{update}"),
            None => build,
        },
        installed: number("InstallDate")?.map(|seconds| i64::from(seconds) * 1000),
        started: None,
        belongs_to: None,
    })
}

fn known_as(name: &str, build: &str) -> String {
    let is_11 = build.parse().is_ok_and(|build: u32| build >= FIRST_WINDOWS_11);
    match name.strip_prefix("Windows 10") {
        Some(edition) if is_11 => format!("Windows 11{edition}"),
        _ => name.to_owned(),
    }
}

fn membership() -> Result<Option<Membership>, WinError> {
    let (mut name, mut kind) = (PWSTR::null(), NETSETUP_JOIN_STATUS::default());
    // SAFETY: Windows makes the text, and it is given back after it has been copied.
    let (result, name) = unsafe {
        let result = NetGetJoinInformation(None, &mut name, &mut kind);
        let copy = if name.is_null() { None } else { name.to_string().ok() };
        NetApiBufferFree(Some(name.0.cast()));
        (result, copy)
    };
    super::people::checked(result, NERR_Success).doing("finding out where this PC belongs")?;
    Ok(name.filter(|name| !name.is_empty()).and_then(|name| match kind {
        kind if kind == NetSetupDomainName => Some(Membership::Domain(name)),
        kind if kind == NetSetupWorkgroupName => Some(Membership::Workgroup(name)),
        _ => None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_11_is_called_by_its_name() {
        assert_eq!(known_as("Windows 10 Pro", "26200"), "Windows 11 Pro");
        assert_eq!(known_as("Windows 10 Pro", "19045"), "Windows 10 Pro");
        assert_eq!(known_as("Windows 11 Education", "26200"), "Windows 11 Education");
        assert_eq!(known_as("Windows Server 2025", "26100"), "Windows Server 2025");
    }
}
