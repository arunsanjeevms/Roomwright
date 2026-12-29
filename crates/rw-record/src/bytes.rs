//! Reads numbers out of files that may be damaged.

use std::io::{self, Read, Seek, SeekFrom};

/// What is left to read. Everything returns `None` once there is too little of it.
#[derive(Clone, Copy)]
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    pub fn array<const COUNT: usize>(&mut self) -> Option<[u8; COUNT]> {
        self.take(COUNT)?.try_into().ok()
    }

    pub fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_be_bytes)
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_be_bytes)
    }

    pub fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_be_bytes)
    }
}

/// Reads a piece of a file. `None` if it is empty or not all there. Ask only for what
/// can be in the file, because room for it is made beforehand.
pub fn read_at<R: Read + Seek>(source: &mut R, at: u64, size: u64) -> io::Result<Option<Vec<u8>>> {
    let Ok(size) = usize::try_from(size) else { return Ok(None) };
    if size == 0 {
        return Ok(None);
    }
    source.seek(SeekFrom::Start(at))?;
    let mut bytes = vec![0; size];
    match source.read_exact(&mut bytes) {
        Ok(()) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
        Err(error) => Err(error),
    }
}
