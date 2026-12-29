//! The accounts of this PC: those that it made itself, and those from elsewhere that
//! have been used here.

use rw_proto::Account;
use windows::{
    Win32::{
        Foundation::{FILETIME, HLOCAL, LocalFree, WIN32_ERROR},
        NetworkManagement::NetManagement::{
            FILTER_NORMAL_ACCOUNT, LOCALGROUP_MEMBERS_INFO_0, MAX_PREFERRED_LENGTH, NERR_Success,
            NetApiBufferFree, NetLocalGroupGetMembers, NetUserEnum, NetUserGetInfo,
            UF_ACCOUNTDISABLE, USER_INFO_0, USER_INFO_4, USER_PRIV_ADMIN,
        },
        Security::{
            Authorization::ConvertSidToStringSidW, CreateWellKnownSid, LookupAccountSidW, PSID,
            SECURITY_MAX_SID_SIZE, SID_NAME_USE, WinBuiltinAdministratorsSid,
        },
    },
    core::{PCWSTR, PWSTR},
};

use super::ms_since_1970;
use crate::{
    Doing, WinError,
    registry::{Key, Root, Value},
    running::moment,
    wide,
};

const PROFILES: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";

/// Those that can be used come first.
pub(super) fn accounts() -> Result<Vec<Account>, WinError> {
    let (mut accounts, mut numbers) = (Vec::new(), Vec::new());
    for name in own_names()? {
        // It may have been deleted in between.
        if let Some((account, number)) = own_account(&name) {
            accounts.push(account);
            numbers.push(number);
        }
    }
    accounts.extend(from_elsewhere(&numbers)?);
    accounts.sort_by_cached_key(|account| (account.is_off, account.name.to_lowercase()));
    Ok(accounts)
}

/// Gives memory back that these functions have made.
struct Given(*mut u8);

impl Drop for Given {
    fn drop(&mut self) {
        // SAFETY: Windows made it, and nobody else gives it back. Null does nothing.
        unsafe { NetApiBufferFree(Some(self.0.cast())) };
    }
}

pub(super) fn checked(result: u32, fine: u32) -> windows::core::Result<()> {
    if result == fine { Ok(()) } else { Err(WIN32_ERROR(result).into()) }
}

fn own_names() -> Result<Vec<String>, WinError> {
    let mut list = Given(std::ptr::null_mut());
    let (mut count, mut total) = (0, 0);
    // SAFETY: Windows makes a list of `count` records and the texts that these point to.
    // It stays until `list` goes.
    unsafe {
        let result = NetUserEnum(
            None,
            0,
            FILTER_NORMAL_ACCOUNT,
            &mut list.0,
            MAX_PREFERRED_LENGTH,
            &mut count,
            &mut total,
            None,
        );
        checked(result, NERR_Success).doing("listing the accounts")?;
        if list.0.is_null() {
            return Ok(Vec::new());
        }
        let records = std::slice::from_raw_parts(list.0.cast::<USER_INFO_0>(), count as usize);
        Ok(records.iter().filter_map(|record| record.usri0_name.to_string().ok()).collect())
    }
}

/// An account that this PC made, and its number.
fn own_account(name: &str) -> Option<(Account, String)> {
    let name = wide(name);
    let mut found = Given(std::ptr::null_mut());
    // SAFETY: the name ends in a zero. Windows makes one record and the texts that it
    // points to, which stay until `found` goes.
    unsafe {
        let result = NetUserGetInfo(None, PCWSTR(name.as_ptr()), 4, &mut found.0);
        checked(result, NERR_Success).ok()?;
        let record = found.0.cast::<USER_INFO_4>().as_ref()?;
        let text = |text: PWSTR| {
            if text.is_null() { String::new() } else { text.to_string().unwrap_or_default() }
        };
        let last = record.usri4_last_logon;
        let account = Account {
            name: text(record.usri4_name),
            full_name: text(record.usri4_full_name),
            is_admin: record.usri4_priv == USER_PRIV_ADMIN,
            is_off: record.usri4_flags.0 & UF_ACCOUNTDISABLE.0 != 0,
            last_sign_in: (last != 0).then_some(i64::from(last) * 1000),
        };
        Some((account, number_of(record.usri4_user_sid)?))
    }
}

/// # Safety
/// The number must be one that Windows has given.
unsafe fn number_of(sid: PSID) -> Option<String> {
    let mut text = PWSTR::null();
    // SAFETY: the caller sees to the number. The text is given back after it has been
    // copied.
    unsafe {
        ConvertSidToStringSidW(sid, &mut text).ok()?;
        let number = text.to_string().ok();
        LocalFree(Some(HLOCAL(text.0.cast())));
        number
    }
}

/// People from a domain or the cloud who have a folder here. What they are called is
/// taken from that, because asking for it could take minutes without the network.
fn from_elsewhere(own: &[String]) -> Result<Vec<Account>, WinError> {
    let Some(list) = Key::open(Root::Machine, PROFILES)? else { return Ok(Vec::new()) };
    let is_person = |number: &String| {
        (number.starts_with("S-1-5-21-") || number.starts_with("S-1-12-1-"))
            && !own.contains(number)
    };
    let numbers: Vec<_> = list.keys()?.into_iter().filter(is_person).collect();
    let admins = if numbers.is_empty() { Vec::new() } else { administrators() };
    Ok(numbers
        .into_iter()
        .filter_map(|number| {
            let key = Key::open(Root::Machine, &format!(r"{PROFILES}\{number}")).ok()??;
            let folder = key.get("ProfileImagePath").ok()??.into_text()?;
            let half = |name| match key.get(name) {
                Ok(Some(Value::Number(half))) => half,
                _ => 0,
            };
            let loaded = FILETIME {
                dwLowDateTime: half("LocalProfileLoadTimeLow"),
                dwHighDateTime: half("LocalProfileLoadTimeHigh"),
            };
            Some(Account {
                name: folder.rsplit('\\').next().filter(|name| !name.is_empty())?.to_owned(),
                full_name: String::new(),
                is_admin: admins.contains(&number),
                is_off: false,
                last_sign_in: moment(loaded).map(ms_since_1970),
            })
        })
        .collect())
}

/// The numbers of all who are administrators by themselves. Whoever is one through a
/// group of the domain isn't among them.
fn administrators() -> Vec<String> {
    let Some(group) = administrators_name() else { return Vec::new() };
    let group = wide(group);
    let mut list = Given(std::ptr::null_mut());
    let (mut count, mut total) = (0, 0);
    // SAFETY: the name ends in a zero. Windows makes a list of `count` records and the
    // numbers that these point to, which stay until `list` goes.
    unsafe {
        let result = NetLocalGroupGetMembers(
            None,
            PCWSTR(group.as_ptr()),
            0,
            &mut list.0,
            MAX_PREFERRED_LENGTH,
            &mut count,
            &mut total,
            None,
        );
        if checked(result, NERR_Success).is_err() || list.0.is_null() {
            return Vec::new();
        }
        let records = list.0.cast::<LOCALGROUP_MEMBERS_INFO_0>();
        let records = std::slice::from_raw_parts(records, count as usize);
        records.iter().filter_map(|record| number_of(record.lgrmi0_sid)).collect()
    }
}

/// The group is called something else in every language.
fn administrators_name() -> Option<String> {
    let mut sid = [0u64; 16];
    let (mut size, mut kind) = (SECURITY_MAX_SID_SIZE, SID_NAME_USE::default());
    let (mut name, mut domain) = ([0u16; 257], [0u16; 257]);
    let (mut length, mut domain_length) = (name.len() as u32, domain.len() as u32);
    let sid = PSID(sid.as_mut_ptr().cast());
    // SAFETY: every buffer has the size that is passed.
    unsafe {
        CreateWellKnownSid(WinBuiltinAdministratorsSid, None, Some(sid), &mut size).ok()?;
        LookupAccountSidW(
            None,
            sid,
            Some(PWSTR(name.as_mut_ptr())),
            &mut length,
            Some(PWSTR(domain.as_mut_ptr())),
            &mut domain_length,
            &mut kind,
        )
        .ok()?;
    }
    String::from_utf16(&name[..length as usize]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This looks at the PC that runs the test. It says nothing about what it finds.
    #[test]
    fn everyone_is_listed_once() {
        let accounts = accounts().unwrap();
        let mut names: Vec<_> = accounts.iter().map(|a| a.name.to_lowercase()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), accounts.len());
        let own = crate::system::user_name().unwrap().to_lowercase();
        assert!(names.contains(&own), "whoever runs this isn't in the list");
        assert!(accounts.is_sorted_by_key(|account| account.is_off));
    }

    #[test]
    fn a_pc_always_has_an_administrator() {
        assert!(!administrators().is_empty());
        assert!(own_account("nobody is called like this").is_none());
    }
}
