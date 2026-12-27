//! What a program costs the PC.

use std::{os::windows::io::AsRawHandle, time::Duration};

use windows::Win32::{
    Foundation::{FILETIME, HANDLE},
    System::{
        ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        },
        Threading::{GetCurrentProcess, GetProcessTimes},
    },
};

use crate::{Doing, WinError};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Processor time since the program started, on all cores together.
    pub processor: Duration,
    /// Memory that no other program shares, in bytes.
    pub memory: u64,
}

pub fn own() -> Result<Usage, WinError> {
    // SAFETY: takes no arguments, and the result needs no closing.
    of_handle(unsafe { GetCurrentProcess() })
}

pub fn of(child: &std::process::Child) -> Result<Usage, WinError> {
    of_handle(HANDLE(child.as_raw_handle()))
}

fn of_handle(process: HANDLE) -> Result<Usage, WinError> {
    let (mut created, mut ended) = (FILETIME::default(), FILETIME::default());
    let (mut kernel, mut user) = (FILETIME::default(), FILETIME::default());
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    // SAFETY: every pointer is to a value that outlives the calls, and `size` is
    // that of the longer structure, which Windows then fills in.
    unsafe {
        GetProcessTimes(process, &mut created, &mut ended, &mut kernel, &mut user)
            .doing("reading processor time")?;
        let counters = (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>();
        K32GetProcessMemoryInfo(process, counters, size).ok().doing("reading memory use")?;
    }
    // In steps of 100 nanoseconds.
    let steps =
        |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    Ok(Usage {
        processor: Duration::from_nanos((steps(kernel) + steps(user)) * 100),
        memory: memory.PrivateUsage as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_costs_processor_time_and_memory() {
        let before = own().unwrap();
        let block = std::hint::black_box(vec![1u8; 32 * 1024 * 1024]);
        let mut sum = 0u64;
        while own().unwrap().processor < before.processor + Duration::from_millis(30) {
            sum = sum.wrapping_add(block.iter().map(|byte| u64::from(*byte)).sum::<u64>());
        }
        std::hint::black_box(sum);
        assert!(own().unwrap().memory >= before.memory + 30 * 1024 * 1024);
    }
}
