//! The accounts of this PC: their numbers, their rights, and their settings while
//! nobody is signed in to them.

use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::PathBuf,
};

use windows::{
    Win32::{
        Foundation::{ERROR_NOT_ALL_ASSIGNED, GetLastError, HANDLE, HLOCAL, LUID, LocalFree},
        Security::{
            AdjustTokenPrivileges, Authorization::ConvertSidToStringSidW, CheckTokenMembership,
            CreateWellKnownSid, GetTokenInformation, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
            PSID, SE_BACKUP_NAME, SE_PRIVILEGE_ENABLED, SE_RESTORE_NAME, SECURITY_MAX_SID_SIZE,
            TOKEN_ACCESS_MASK, TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION_TYPE,
            TOKEN_INFORMATION_CLASS, TOKEN_PRIVILEGES, TOKEN_QUERY, TOKEN_USER, TokenElevation,
            TokenElevationType, TokenElevationTypeFull, TokenElevationTypeLimited, TokenUser,
            WinBuiltinAdministratorsSid,
        },
        System::{
            Registry::{HKEY_USERS, RegLoadKeyW, RegUnLoadKeyW},
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    },
    core::{BOOL, PCWSTR, PWSTR},
};

use crate::{
    Doing, WinError,
    registry::{Key, Root, Value},
    wide,
};

/// Room for an account's number, and for what Windows puts in front of it.
type Buffer = [u64; 16];

fn own_token(rights: TOKEN_ACCESS_MASK) -> windows::core::Result<OwnedHandle> {
    let mut token = HANDLE::default();
    // SAFETY: the token is owned right away.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), rights, &mut token)?;
        Ok(OwnedHandle::from_raw_handle(token.0))
    }
}

/// Windows wants a program to say that it is about to use one of its special rights.
/// `doing` is what it needs the right for.
pub(crate) fn claim(right: PCWSTR, doing: &'static str) -> Result<(), WinError> {
    let claim = || -> windows::core::Result<()> {
        let token = own_token(TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY)?;
        let mut wanted = LUID::default();
        // SAFETY: every pointer is to a value that outlives its call.
        unsafe {
            LookupPrivilegeValueW(None, right, &mut wanted)?;
            let right = LUID_AND_ATTRIBUTES { Luid: wanted, Attributes: SE_PRIVILEGE_ENABLED };
            let change = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [right] };
            AdjustTokenPrivileges(
                HANDLE(token.as_raw_handle()),
                false,
                Some(&change),
                0,
                None,
                None,
            )?;
            // It also succeeds if it changed nothing, and only says so here.
            match GetLastError() {
                ERROR_NOT_ALL_ASSIGNED => Err(ERROR_NOT_ALL_ASSIGNED.into()),
                _ => Ok(()),
            }
        }
    };
    claim().doing(doing)
}

fn ask<T: Default>(token: &OwnedHandle, what: TOKEN_INFORMATION_CLASS) -> Option<T> {
    let mut answer = T::default();
    let (size, mut length) = (size_of::<T>() as u32, 0);
    let (token, place) = (HANDLE(token.as_raw_handle()), Some((&raw mut answer).cast()));
    // SAFETY: Windows knows how much room `answer` has.
    unsafe { GetTokenInformation(token, what, place, size, &mut length) }.ok()?;
    Some(answer)
}

/// Whether this program may change the PC as a whole right now.
pub fn is_elevated() -> bool {
    let token = own_token(TOKEN_QUERY).ok();
    token.and_then(|token| ask::<u32>(&token, TokenElevation)).is_some_and(|answer| answer != 0)
}

/// Whether whoever runs this program is an administrator, even if Windows would ask
/// them first.
pub fn is_admin() -> bool {
    let kind: Option<TOKEN_ELEVATION_TYPE> =
        own_token(TOKEN_QUERY).ok().and_then(|token| ask(&token, TokenElevationType));
    // Only administrators have two sets of rights. Everybody else has the usual one,
    // and so do administrators on a PC that never asks.
    kind.is_some_and(|kind| [TokenElevationTypeFull, TokenElevationTypeLimited].contains(&kind))
        || is_among_administrators()
}

fn is_among_administrators() -> bool {
    let mut group: Buffer = Default::default();
    let mut size = SECURITY_MAX_SID_SIZE;
    let mut is_member = BOOL::default();
    let group = PSID(group.as_mut_ptr().cast());
    // SAFETY: the buffer has the size that is passed and room for any number.
    unsafe {
        CreateWellKnownSid(WinBuiltinAdministratorsSid, None, Some(group), &mut size)
            .and_then(|()| CheckTokenMembership(None, group, &mut is_member))
            .is_ok_and(|()| is_member.as_bool())
    }
}

/// The number of whoever runs this program, such as "S-1-5-21-1-2-3-1001".
pub fn own_account() -> Result<String, WinError> {
    let doing = "looking up this account";
    account_of(&own_token(TOKEN_QUERY).doing(doing)?).doing(doing)
}

pub(crate) fn account_of(token: &OwnedHandle) -> windows::core::Result<String> {
    let mut answer: Buffer = Default::default();
    let (size, mut length) = (size_of::<Buffer>() as u32, 0);
    let token = HANDLE(token.as_raw_handle());
    // SAFETY: Windows knows how much room there is. What it writes starts with a
    // `TOKEN_USER`, which points into the same buffer. The text is given back after
    // it has been copied.
    unsafe {
        let place = Some(answer.as_mut_ptr().cast());
        GetTokenInformation(token, TokenUser, place, size, &mut length)?;
        let user = answer.as_ptr().cast::<TOKEN_USER>().read();
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let account = text.to_string();
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(account?)
    }
}

/// The settings of an account that nobody is signed in to. As long as this is held,
/// they are in the registry beside those of everybody else.
pub struct AwayAccount(Vec<u16>);

impl AwayAccount {
    /// Only a service can do this. `None` if this PC doesn't know the account any more.
    pub fn load(account: &str) -> Result<Option<Self>, WinError> {
        let doing = "opening the settings of an account";
        let Some(folder) = profile_of(account)? else { return Ok(None) };
        for right in [SE_BACKUP_NAME, SE_RESTORE_NAME] {
            claim(right, doing)?;
        }
        let (name, file) = (wide(account), wide(format!(r"{folder}\NTUSER.DAT")));
        // SAFETY: both texts end in a zero.
        unsafe { RegLoadKeyW(HKEY_USERS, PCWSTR(name.as_ptr()), PCWSTR(file.as_ptr())) }
            .ok()
            .doing(doing)?;
        Ok(Some(Self(name)))
    }
}

impl Drop for AwayAccount {
    fn drop(&mut self) {
        // SAFETY: the name ends in a zero, and this program has loaded it.
        let gone = unsafe { RegUnLoadKeyW(HKEY_USERS, PCWSTR(self.0.as_ptr())) };
        if let Err(error) = gone.ok() {
            tracing::warn!(%error, "the settings of an account stay open");
        }
    }
}

/// Everybody who has a folder on this PC is listed here under their number.
pub(crate) const PROFILES: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";

/// The folders of everybody who has ever signed in here.
pub fn profiles() -> Result<Vec<PathBuf>, WinError> {
    let Some(list) = Key::open(Root::Machine, PROFILES)? else { return Ok(Vec::new()) };
    list.keys()?
        .into_iter()
        .filter(|number| is_person(number))
        .filter_map(|number| profile_of(&number).transpose())
        .map(|folder| folder.map(PathBuf::from))
        .collect()
}

/// Whether a number belongs to somebody from this PC, a domain or the cloud, and not to
/// a service.
pub(crate) fn is_person(number: &str) -> bool {
    number.starts_with("S-1-5-21-") || number.starts_with("S-1-12-1-")
}

/// The folder where an account keeps everything.
fn profile_of(account: &str) -> Result<Option<String>, WinError> {
    let path = format!(r"{PROFILES}\{account}");
    let folder = Key::open(Root::Machine, &path)?
        .map_or(Ok(None), |key| key.get("ProfileImagePath"))?
        .and_then(Value::into_text);
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_account_has_a_number_and_a_folder() {
        let account = own_account().unwrap();
        assert!(account.starts_with("S-1-5-"), "{account}");
        let folder = profile_of(&account).unwrap().unwrap();
        let home = std::env::var("USERPROFILE").unwrap();
        assert_eq!(folder.to_lowercase(), home.to_lowercase());
        assert_eq!(profile_of("S-1-5-21-1-2-3-4567").unwrap(), None);
        assert!(profiles().unwrap().contains(&PathBuf::from(folder)));
        // Its settings are open, so they can be found under its number.
        assert!(Key::open(Root::Users, &account).unwrap().is_some());
    }

    #[test]
    fn whoever_has_the_rights_now_is_an_administrator() {
        assert!(is_admin() || !is_elevated());
    }

    /// Without the rights of a service this must not work, and nothing is changed.
    #[test]
    fn nobody_else_opens_the_settings_of_an_account() {
        assert!(AwayAccount::load("S-1-5-21-1-2-3-4567").unwrap().is_none());
        if !is_elevated() {
            assert!(claim(SE_RESTORE_NAME, "trying").is_err());
        }
    }
}
