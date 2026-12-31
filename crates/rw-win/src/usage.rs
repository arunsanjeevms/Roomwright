//! What a program costs the PC.

use std::{
    collections::HashMap,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    time::{Duration, SystemTime},
};

use windows::Win32::{
    Foundation::{FILETIME, HANDLE},
    System::{
        ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        },
        Threading::{
            GetCurrentProcess, GetProcessHandleCount, GetProcessTimes, OpenProcess,
            PROCESS_QUERY_LIMITED_INFORMATION,
        },
    },
};

use crate::{
    Doing, WinError,
    running::{all_processes, moment},
    system::{description, process_path},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Processor time since the program started, on all cores together.
    pub processor: Duration,
    /// Memory that no other program shares, in bytes.
    pub memory: u64,
}

/// One copy of a program, and what it has cost since it started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cost {
    pub process: u32,
    pub started: SystemTime,
    /// What people call it.
    pub name: String,
    /// Its file, such as "notepad.exe".
    pub file: String,
    pub usage: Usage,
}

/// Finds out what everything on this PC costs. It remembers names, because reading them
/// takes a while.
#[derive(Default)]
pub struct CostWatcher {
    names: HashMap<String, String>,
}

impl CostWatcher {
    /// Whatever may not be looked at is left out. An ordinary user sees little more than
    /// their own programs, and a service nearly everything.
    pub fn look(&mut self) -> Result<Vec<Cost>, WinError> {
        let mut costs = Vec::new();
        for (process, file) in all_processes()? {
            let Some((usage, started)) = usage_of(process) else { continue };
            let Some(path) = process_path(process) else { continue };
            let name = self.names.entry(path).or_insert_with_key(|path| {
                let stem = || Path::new(path).file_stem().unwrap_or_default().to_string_lossy();
                description(path).unwrap_or_else(|| stem().into_owned())
            });
            costs.push(Cost { process, started, name: name.clone(), file, usage });
        }
        Ok(costs)
    }
}

fn usage_of(process: u32) -> Option<(Usage, SystemTime)> {
    // SAFETY: the handle is owned right away.
    let handle = unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        OwnedHandle::from_raw_handle(handle.0)
    };
    let (usage, started) = look_at(HANDLE(handle.as_raw_handle())).ok()?;
    Some((usage, moment(started)?))
}

pub fn own() -> Result<Usage, WinError> {
    // SAFETY: takes no arguments, and the result needs no closing.
    of_handle(unsafe { GetCurrentProcess() })
}

pub fn of(child: &std::process::Child) -> Result<Usage, WinError> {
    of_handle(HANDLE(child.as_raw_handle()))
}

/// How many files, connections, events and so on this program has open.
pub fn own_handles() -> Result<u32, WinError> {
    // SAFETY: takes no arguments, and the result needs no closing.
    count_handles(unsafe { GetCurrentProcess() })
}

pub fn handles_of(child: &std::process::Child) -> Result<u32, WinError> {
    count_handles(HANDLE(child.as_raw_handle()))
}

fn count_handles(process: HANDLE) -> Result<u32, WinError> {
    let mut count = 0;
    // SAFETY: the pointer is to a value that outlives the call.
    unsafe { GetProcessHandleCount(process, &raw mut count) }.doing("counting handles")?;
    Ok(count)
}

fn of_handle(process: HANDLE) -> Result<Usage, WinError> {
    look_at(process).map(|(usage, _)| usage)
}

/// What a process costs, and when it started.
fn look_at(process: HANDLE) -> Result<(Usage, FILETIME), WinError> {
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
    let usage = Usage {
        processor: Duration::from_nanos((steps(kernel) + steps(user)) * 100),
        memory: memory.PrivateUsage as u64,
    };
    Ok((usage, created))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_program_is_among_all_others() {
        let mut watcher = CostWatcher::default();
        let costs = watcher.look().unwrap();
        let own = costs.iter().find(|cost| cost.process == std::process::id()).unwrap();
        let path = std::env::current_exe().unwrap();
        assert_eq!(own.file, path.file_name().unwrap().to_string_lossy());
        assert_eq!(own.name, path.file_stem().unwrap().to_string_lossy());
        assert!(own.usage.memory > 0 && own.started <= SystemTime::now());
        let again = watcher.look().unwrap();
        let own_again = again.iter().find(|cost| cost.process == own.process).unwrap();
        assert!(own_again.started == own.started);
        assert!(own_again.usage.processor >= own.usage.processor);
    }

    #[test]
    fn open_files_are_counted() {
        let path = std::env::current_exe().unwrap();
        let before = own_handles().unwrap();
        let files: Vec<_> = (0..200).map(|_| std::fs::File::open(&path).unwrap()).collect();
        let more = own_handles().unwrap();
        drop(files);
        // Other tests open and close files at the same time.
        assert!(more > before + 100, "{before} before, {more} with 200 files");
    }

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
