//! Choosing between the monitors of a PC.

use rw_proto::{MonitorChoice, MonitorInfo};

/// What a list of them offers: each by its number, then all together. Empty if
/// there is nothing to choose.
pub fn names(monitors: &[MonitorInfo]) -> Vec<String> {
    if monitors.len() < 2 {
        return Vec::new();
    }
    let each = (1..=monitors.len()).map(|number| format!("Monitor {number}"));
    each.chain(["All monitors".to_owned()]).collect()
}

/// Where the main monitor is in that list.
pub fn main_one(monitors: &[MonitorInfo]) -> i32 {
    monitors.iter().position(|monitor| monitor.primary).unwrap_or(0) as i32
}

/// What was picked from a list with this many entries.
pub fn picked(index: i32, entries: usize) -> MonitorChoice {
    match usize::try_from(index) {
        Ok(index) if entries > 1 && index + 1 == entries => MonitorChoice::All,
        Ok(index) if entries > 1 => MonitorChoice::Index(index as u8),
        _ => MonitorChoice::Primary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(primary: bool) -> MonitorInfo {
        MonitorInfo { name: String::new(), left: 0, top: 0, width: 800, height: 600, primary }
    }

    #[test]
    fn every_entry_in_the_list_means_something() {
        let two = [monitor(false), monitor(true)];
        let list = names(&two);
        assert_eq!(list, ["Monitor 1", "Monitor 2", "All monitors"]);
        assert_eq!(main_one(&two), 1);
        let picks = [0, 1, 2].map(|index| picked(index, list.len()));
        assert_eq!(picks, [MonitorChoice::Index(0), MonitorChoice::Index(1), MonitorChoice::All]);

        assert!(names(&[monitor(true)]).is_empty(), "one monitor is no choice");
        for index in [-1, 0, 7] {
            assert_eq!(picked(index, 0), MonitorChoice::Primary);
        }
    }
}
