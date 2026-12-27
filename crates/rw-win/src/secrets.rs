//! Protects private keys on disk using Windows data protection (DPAPI).

use std::{fs, io, path::PathBuf};

use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_LOCAL_MACHINE, CRYPTPROTECT_UI_FORBIDDEN,
            CryptProtectData, CryptUnprotectData,
        },
    },
    core::PCWSTR,
};
use zeroize::{Zeroize, Zeroizing};

use crate::{Doing, WinError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Only this Windows user can unprotect it. Used by the console.
    User,
    /// Any program on this PC can unprotect it, so the file also needs
    /// permissions that keep students out. Used by the student service.
    Machine,
}

/// Seals `plain`. The same `purpose` is needed to unseal it, which stops one
/// kind of secret being swapped for another.
pub fn protect(plain: &[u8], purpose: &str, scope: Scope) -> Result<Vec<u8>, WinError> {
    let mut flags = CRYPTPROTECT_UI_FORBIDDEN;
    if scope == Scope::Machine {
        flags |= CRYPTPROTECT_LOCAL_MACHINE;
    }
    let (input, entropy) = (blob(plain), blob(purpose.as_bytes()));
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: the blobs describe live slices that are only read, and `output`
    // receives a buffer that `take` frees.
    unsafe {
        CryptProtectData(&input, PCWSTR::null(), Some(&entropy), None, None, flags, &mut output)
            .doing("protecting a private key")?;
        Ok(take(output).to_vec())
    }
}
