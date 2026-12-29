//! What this PC is and has, for the report that a teacher asks for.
//!
//! This only reads what Windows keeps ready. It knows no passwords, and asks nothing in
//! the network. For the names of wireless networks it has to run as a service or an
//! administrator, and for everything else it needs no special rights.

mod computer;
mod network;
mod people;
mod programs;
mod volumes;

use std::time::{SystemTime, UNIX_EPOCH};

use rw_proto::{Day, SystemReport};
use windows::Win32::Foundation::SYSTEMTIME;

use crate::WinError;

/// Everything about this PC, for whoever may see it all.
pub fn read() -> SystemReport {
    let mut unread = Vec::new();
    let mut noting = Noting(&mut unread);
    let (computer, windows) = (computer::computer(&mut noting), computer::windows(&mut noting));
    let people = rw_proto::People {
        accounts: noting.or_nothing("who has an account", people::accounts()),
        wireless: noting.or_nothing("which wireless networks it knows", network::wireless()),
        neighbours: noting.or_nothing("what else is in its network", network::neighbours()),
    };
    SystemReport {
        at: ms_since_1970(SystemTime::now()),
        computer,
        windows,
        volumes: volumes::list(),
        connections: noting.or_nothing("how it is connected", network::connections()),
        programs: noting.or_nothing("which programs are installed", programs::list()),
        people: Some(people),
        unread,
    }
}

/// Remembers what didn't work, so that a report never looks complete when it isn't.
struct Noting<'a>(&'a mut Vec<String>);

impl Noting<'_> {
    fn or_nothing<T: Default>(&mut self, what: &str, read: Result<T, WinError>) -> T {
        read.unwrap_or_else(|error| {
            tracing::warn!(%error, "the report doesn't say {what}");
            self.0.push(what.to_owned());
            T::default()
        })
    }
}

fn ms_since_1970(time: SystemTime) -> i64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

/// `None` if nothing sensible stands there.
fn day_of(time: &SYSTEMTIME) -> Option<Day> {
    let is_day = (1970..=9999).contains(&time.wYear)
        && (1..=12).contains(&time.wMonth)
        && (1..=31).contains(&time.wDay);
    is_day.then_some((time.wYear as i16, time.wMonth as i8, time.wDay as i8))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::is_elevated;

    #[test]
    fn only_real_days_are_told() {
        let time = SYSTEMTIME { wYear: 2026, wMonth: 12, wDay: 29, ..SYSTEMTIME::default() };
        assert_eq!(day_of(&time), Some((2026, 12, 29)));
        assert_eq!(day_of(&SYSTEMTIME::default()), None);
    }

    /// This looks at the PC that runs the test. It says nothing about what it finds.
    #[test]
    fn a_real_report_has_everything() {
        let start = std::time::Instant::now();
        let report = read();
        assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
        let missing: &[&str] =
            if is_elevated() { &[] } else { &["which wireless networks it knows"] };
        assert_eq!(report.unread, missing);
        let computer = &report.computer;
        assert!(!computer.name.is_empty() && !computer.model.is_empty());
        assert!(!computer.processor.is_empty() && computer.threads > 0);
        assert!(computer.memory > 1 << 30 && computer.memory_free < computer.memory);
        let windows = &report.windows;
        assert!(windows.name.starts_with("Windows 1"), "{}", windows.name);
        assert!(windows.build.contains('.') && !windows.version.is_empty());
        assert!(windows.started.is_some_and(|started| started < report.at));
        assert!(windows.installed.is_some_and(|installed| installed < report.at));
        assert!(windows.belongs_to.is_some());
        let own = report.volumes.iter().find(|volume| volume.letter == "C:").unwrap();
        assert!(own.size > own.free && own.free > 0 && !own.format.is_empty());
        assert!(!report.connections.is_empty());
        assert!(!report.programs.is_empty());
        let people = report.people.unwrap();
        assert!(people.accounts.iter().any(|account| account.is_admin && !account.is_off));
        assert!(people.accounts.iter().all(|account| !account.name.is_empty()));
    }
}
