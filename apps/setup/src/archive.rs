//! The programs inside the installer, packed together. Much of what is in them is the
//! same, so this takes far less room than each on its own.

use rw_win::packing::{pack, unpack};
use sha2::{Digest, Sha256};

use crate::{SetupError, files::Files};

/// What an archive starts with. The number is for the case that this ever changes.
const MARK: &[u8; 8] = b"RWPACK01";
/// More than there will ever be. Whatever claims more is damaged.
const MOST: u64 = 1 << 30;

/// Packs files. This belongs to building the installer, and takes about half a minute.
pub fn make(files: &[(&str, Vec<u8>)]) -> Result<Vec<u8>, SetupError> {
    let mut archive = MARK.to_vec();
    archive.extend((files.len() as u32).to_le_bytes());
    let mut all = Vec::new();
    for (name, bytes) in files {
        archive.extend((name.len() as u32).to_le_bytes());
        archive.extend(name.as_bytes());
        archive.extend((bytes.len() as u64).to_le_bytes());
        all.extend(bytes);
    }
    archive.extend(Sha256::digest(&all));
    archive.extend(pack(&all)?);
    Ok(archive)
}

/// What stands before the packed bytes.
pub struct Archive<'a> {
    files: Vec<(&'a str, usize)>,
    sum: &'a [u8; 32],
    packed: &'a [u8],
}

impl<'a> Archive<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self, SetupError> {
        Self::parse(bytes).ok_or(SetupError::Damaged)
    }

    fn parse(bytes: &'a [u8]) -> Option<Self> {
        let rest = bytes.strip_prefix(MARK)?;
        let (count, mut rest) = rest.split_first_chunk()?;
        let (mut files, mut total) = (Vec::new(), 0);
        for _ in 0..u32::from_le_bytes(*count) {
            let (length, after) = rest.split_first_chunk()?;
            let (name, after) = after.split_at_checked(u32::from_le_bytes(*length) as usize)?;
            let (length, after) = after.split_first_chunk()?;
            let length = u64::from_le_bytes(*length);
            total = length.checked_add(total).filter(|total| *total <= MOST)?;
            files.push((str::from_utf8(name).ok()?, length as usize));
            rest = after;
        }
        let (sum, packed) = rest.split_first_chunk()?;
        Some(Self { files, sum, packed })
    }

    /// How many bytes these files have.
    pub fn size(&self, names: &[&str]) -> usize {
        self.files.iter().filter(|(name, _)| names.contains(name)).map(|(_, size)| size).sum()
    }

    /// Unpacks these files. A checksum shows whether the installer is whole.
    pub fn unpack(&self, names: &[&'static str]) -> Result<Files, SetupError> {
        let length = self.files.iter().map(|(_, length)| length).sum();
        let all = unpack(self.packed, length).map_err(|_| SetupError::Damaged)?;
        if Sha256::digest(&all).as_slice() != self.sum {
            return Err(SetupError::Damaged);
        }
        let find = |wanted: &'static str| {
            let mut start = 0;
            for (name, length) in &self.files {
                let end = start + length;
                if *name == wanted {
                    return Ok((wanted, all[start..end].to_vec()));
                }
                start = end;
            }
            // It was built without that program.
            Err(SetupError::Damaged)
        };
        names.iter().map(|name| find(name)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_come_out_as_they_went_in() {
        let (one, two) = (b"a program ".repeat(100), Vec::new());
        let packed = make(&[("one.exe", one.clone()), ("two.txt", two.clone())]).unwrap();
        let archive = Archive::read(&packed).unwrap();
        assert_eq!((archive.size(&["one.exe"]), archive.size(&["two.txt", "three"])), (1000, 0));
        assert_eq!(
            archive.unpack(&["two.txt", "one.exe"]).unwrap(),
            [("two.txt", two), ("one.exe", one)]
        );
        assert!(archive.unpack(&["one.exe", "three.exe"]).is_err());
    }

    #[test]
    fn a_damaged_installer_is_noticed() {
        let whole = make(&[("one.exe", b"a program ".repeat(100))]).unwrap();
        let opens = |bytes: &[u8]| {
            Archive::read(bytes).and_then(|archive| archive.unpack(&["one.exe"])).is_ok()
        };
        assert!(opens(&whole));
        assert!(!opens(b"") && !opens(b"RWPACK01") && !opens(&whole[..whole.len() - 1]));
        for at in 0..whole.len() {
            let mut damaged = whole.clone();
            damaged[at] ^= 0x10;
            // Some bytes of the packed part don't matter. Then what comes out is right.
            if let Ok(files) = Archive::read(&damaged).and_then(|it| it.unpack(&["one.exe"])) {
                assert_eq!(files[0].1, b"a program ".repeat(100), "{at}");
            }
        }
    }
}
