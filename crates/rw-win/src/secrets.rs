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

pub fn unprotect(sealed: &[u8], purpose: &str) -> Result<Zeroizing<Vec<u8>>, WinError> {
    let (input, entropy) = (blob(sealed), blob(purpose.as_bytes()));
    let mut output = CRYPT_INTEGER_BLOB::default();
    let flags = CRYPTPROTECT_UI_FORBIDDEN;
    // SAFETY: as in `protect`.
    unsafe {
        CryptUnprotectData(&input, None, Some(&entropy), None, None, flags, &mut output)
            .doing("reading a protected private key")?;
        Ok(take(output))
    }
}

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() }
}

/// Copies a buffer Windows allocated, then wipes and frees the original.
///
/// # Safety
/// `output` must have been filled in by a successful DPAPI call and not freed.
unsafe fn take(output: CRYPT_INTEGER_BLOB) -> Zeroizing<Vec<u8>> {
    if output.pbData.is_null() {
        return Zeroizing::new(Vec::new());
    }
    // SAFETY: the caller guarantees `cbData` readable bytes that we now own.
    unsafe {
        let bytes = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copy = Zeroizing::new(bytes.to_vec());
        bytes.zeroize();
        LocalFree(Some(HLOCAL(output.pbData.cast())));
        copy
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SecretFileError {
    #[error("{path}: {source}")]
    File { path: PathBuf, source: io::Error },
    /// Not replaced by a new secret on purpose: that would silently cut off
    /// every device that trusts the old one.
    #[error("{path} belongs to another user or PC, or is damaged: {source}")]
    Unreadable { path: PathBuf, source: WinError },
    #[error(transparent)]
    Windows(#[from] WinError),
}

/// One secret, sealed in a file.
pub struct SecretFile {
    path: PathBuf,
    purpose: &'static str,
    scope: Scope,
}

impl SecretFile {
    pub fn new(path: impl Into<PathBuf>, purpose: &'static str, scope: Scope) -> Self {
        Self { path: path.into(), purpose, scope }
    }

    /// `None` if there is no file yet.
    pub fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, SecretFileError> {
        let sealed = match fs::read(&self.path) {
            Ok(sealed) => sealed,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(self.file_error(source)),
        };
        let unreadable = |source| SecretFileError::Unreadable { path: self.path.clone(), source };
        unprotect(&sealed, self.purpose).map(Some).map_err(unreadable)
    }

    /// Writes a new file. An existing one is never overwritten.
    pub fn create(&self, plain: &[u8]) -> Result<(), SecretFileError> {
        use std::io::Write;
        let sealed = protect(plain, self.purpose, self.scope)?;
        if let Some(folder) = self.path.parent() {
            fs::create_dir_all(folder).map_err(|e| self.file_error(e))?;
        }
        let mut file = fs::File::create_new(&self.path).map_err(|e| self.file_error(e))?;
        file.write_all(&sealed).and_then(|()| file.sync_all()).map_err(|e| self.file_error(e))
    }

    /// Puts a new secret in the place of the old one, once it is on disk and can be read
    /// again. Until then, nothing happens to the old one.
    pub fn replace(&self, plain: &[u8]) -> Result<(), SecretFileError> {
        let new = Self { path: self.path.with_extension("new"), ..*self };
        match fs::remove_file(&new.path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(new.file_error(error));
            }
            _ => {}
        }
        new.create(plain)?;
        if new.load()?.is_none_or(|written| written.as_slice() != plain) {
            return Err(new.file_error(io::ErrorKind::InvalidData.into()));
        }
        fs::rename(&new.path, &self.path).map_err(|error| self.file_error(error))
    }

    fn file_error(&self, source: io::Error) -> SecretFileError {
        SecretFileError::File { path: self.path.clone(), source }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_file_is_kept_and_a_damaged_one_is_not_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("keys").join("console.rwkey");
        let file = SecretFile::new(&path, "test key", Scope::User);
        assert!(file.load().unwrap().is_none());
        file.create(b"a private key").unwrap();
        assert_eq!(file.load().unwrap().unwrap().as_slice(), b"a private key");
        assert!(file.create(b"another").is_err(), "an existing key must survive");

        fs::write(&path, b"damaged").unwrap();
        assert!(matches!(file.load(), Err(SecretFileError::Unreadable { .. })));
    }

    #[test]
    fn a_secret_can_be_replaced_even_after_a_try_that_broke_off() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("console.rwkey");
        let file = SecretFile::new(&path, "test key", Scope::User);
        file.create(b"the old one").unwrap();
        fs::write(folder.path().join("console.new"), b"half").unwrap();
        file.replace(b"the new one").unwrap();
        assert_eq!(file.load().unwrap().unwrap().as_slice(), b"the new one");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn secrets_round_trip_in_both_scopes() {
        for scope in [Scope::User, Scope::Machine] {
            let sealed = protect(b"a private key", "test key", scope).unwrap();
            assert!(!sealed.windows(9).any(|w| w == b"a private"));
            assert_eq!(unprotect(&sealed, "test key").unwrap().as_slice(), b"a private key");
        }
    }

    #[test]
    fn the_wrong_purpose_or_damaged_data_is_refused() {
        let mut sealed = protect(b"a private key", "test key", Scope::User).unwrap();
        assert!(unprotect(&sealed, "another key").is_err());
        let middle = sealed.len() / 2;
        sealed[middle] ^= 1;
        assert!(unprotect(&sealed, "test key").is_err());
        assert!(unprotect(b"", "test key").is_err());
    }
}
