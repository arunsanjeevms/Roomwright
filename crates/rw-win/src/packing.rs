//! Makes bytes small with what is built into Windows. For programs, this is about a
//! third better than what zip files use.

use windows::Win32::{
    Foundation::ERROR_INVALID_DATA,
    Storage::Compression::{
        COMPRESS_ALGORITHM_LZMS, COMPRESS_INFORMATION_CLASS_BLOCK_SIZE, COMPRESSOR_HANDLE,
        CloseCompressor, CloseDecompressor, Compress, CreateCompressor, CreateDecompressor,
        DECOMPRESSOR_HANDLE, Decompress, SetCompressorInformation,
    },
};

use crate::{Doing, WinError};

/// What is the same is found within this many bytes. Windows takes no more.
const BLOCK: u32 = 64 * 1024 * 1024;

struct Compressor(COMPRESSOR_HANDLE);

impl Drop for Compressor {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and open.
        let _ = unsafe { CloseCompressor(self.0) };
    }
}

struct Decompressor(DECOMPRESSOR_HANDLE);

impl Drop for Decompressor {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and open.
        let _ = unsafe { CloseDecompressor(self.0) };
    }
}

/// This takes its time. Unpacking doesn't.
pub fn pack(bytes: &[u8]) -> Result<Vec<u8>, WinError> {
    let doing = "packing";
    let mut handle = COMPRESSOR_HANDLE::default();
    // SAFETY: `handle` is writable, and owned right away.
    unsafe { CreateCompressor(COMPRESS_ALGORITHM_LZMS, None, &mut handle) }.doing(doing)?;
    let compressor = Compressor(handle);
    // What can't be made smaller needs a little more room than before.
    let mut packed = vec![0; bytes.len() + bytes.len() / 16 + 64 * 1024];
    let mut length = 0;
    // SAFETY: the handle is open, and Windows is told how long everything is.
    unsafe {
        let block = std::ptr::from_ref(&BLOCK).cast();
        let what = COMPRESS_INFORMATION_CLASS_BLOCK_SIZE;
        SetCompressorInformation(compressor.0, what, block, size_of_val(&BLOCK)).doing(doing)?;
        let (from, to) = (bytes.as_ptr().cast(), packed.as_mut_ptr().cast());
        Compress(compressor.0, Some(from), bytes.len(), Some(to), packed.len(), &mut length)
            .doing(doing)?;
    }
    packed.truncate(length);
    Ok(packed)
}

/// Takes back what [`pack`] did. `length` is how many bytes there were, and anything
/// else is a mistake.
pub fn unpack(packed: &[u8], length: usize) -> Result<Vec<u8>, WinError> {
    let doing = "unpacking";
    let mut handle = DECOMPRESSOR_HANDLE::default();
    // SAFETY: `handle` is writable, and owned right away.
    unsafe { CreateDecompressor(COMPRESS_ALGORITHM_LZMS, None, &mut handle) }.doing(doing)?;
    let decompressor = Decompressor(handle);
    let mut bytes = vec![0; length];
    let (from, to) = (packed.as_ptr().cast(), bytes.as_mut_ptr().cast());
    let mut found = 0;
    // SAFETY: the handle is open, and Windows is told how long everything is.
    unsafe {
        let found = Some(&raw mut found);
        Decompress(decompressor.0, Some(from), packed.len(), Some(to), length, found)
    }
    .and_then(|()| if found == length { Ok(()) } else { Err(ERROR_INVALID_DATA.into()) })
    .doing(doing)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_comes_back() {
        let program = std::fs::read(crate::folders::windows().join("notepad.exe")).unwrap();
        let odd: Vec<u8> =
            (0..70_000u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        for bytes in [&program[..], &odd, b"a"] {
            let packed = pack(bytes).unwrap();
            assert_eq!(unpack(&packed, bytes.len()).unwrap(), bytes);
        }
        assert!(pack(&program).unwrap().len() < program.len() * 3 / 4);
    }

    #[test]
    fn what_was_cut_off_or_has_another_length_is_refused() {
        let bytes = b"the same again and again, the same again and again".repeat(50);
        let packed = pack(&bytes).unwrap();
        assert!(unpack(&packed, bytes.len() - 1).is_err());
        assert!(unpack(&packed, bytes.len() + 1).is_err());
        assert!(unpack(&packed[..packed.len() / 2], bytes.len()).is_err());
        assert!(unpack(b"something else", 20).is_err());
    }
}
