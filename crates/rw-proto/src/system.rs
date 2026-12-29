//! What a PC says about itself when a teacher asks: the computer, Windows, its drives,
//! its network, the people who use it and the programs on it.
//!
//! All times are in milliseconds since 1970. Passwords of any kind are no part of it.

use serde::{Deserialize, Serialize};

use crate::{HardwareAddress, Role};

/// More bytes than this the lists of a report don't take together. It leaves room for
/// everything else in one message.
const LONGEST_LISTS: usize = 800 * 1024;

/// A year, a month and a day.
pub type Day = (i16, i8, i8);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemReport {
    pub at: i64,
    pub computer: Computer,
    pub windows: WindowsFacts,
    pub volumes: Vec<Volume>,
    pub connections: Vec<Connection>,
    pub programs: Vec<InstalledProgram>,
    /// `None` for whoever isn't allowed to see it.
    pub people: Option<People>,
    /// What could not be read, in words that go on from "Windows didn't tell".
    pub unread: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Computer {
    pub name: String,
    /// Who made it and what they call it.
    pub model: String,
    pub serial: Option<String>,
    pub processor: String,
    /// So many things it can do at once.
    pub threads: u32,
    /// In bytes, like everything here that has a size.
    pub memory: u64,
    pub memory_free: u64,
    /// Which firmware it starts with.
    pub firmware: Option<String>,
    pub firmware_from: Option<Day>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowsFacts {
    /// Such as "Windows 11 Pro".
    pub name: String,
    /// Such as "25H2".
    pub version: String,
    /// Such as "26200.7462".
    pub build: String,
    pub installed: Option<i64>,
    pub started: Option<i64>,
    pub belongs_to: Option<Membership>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Membership {
    Workgroup(String),
    Domain(String),
}

/// A drive as people know it, with a letter.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Volume {
    /// Such as "C:".
    pub letter: String,
    /// What somebody has called it. Often nothing.
    pub label: String,
    /// Such as "NTFS".
    pub format: String,
    pub size: u64,
    pub free: u64,
    /// It is meant to be carried around.
    pub removable: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectionKind {
    Cable,
    Wireless,
    #[default]
    Other,
}

/// A way into a network.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    /// Such as "Ethernet".
    pub name: String,
    /// The card or program behind it.
    pub device: String,
    pub kind: ConnectionKind,
    pub hardware: Option<HardwareAddress>,
    pub is_up: bool,
    /// In bits per second, if Windows knows it.
    pub speed: Option<u64>,
    /// With the length of the network's part, such as "10.0.4.21/24".
    pub addresses: Vec<String>,
    pub gateways: Vec<String>,
    pub name_servers: Vec<String>,
    /// Something in the network gives out the addresses.
    pub automatic: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledProgram {
    pub name: String,
    pub version: String,
    pub publisher: String,
    /// As the program's installer noted it.
    pub installed: Option<Day>,
    /// Only somebody who uses this PC has it, and not everyone.
    pub for_one_user: bool,
}

/// What says something about the people who use this PC, and about where it has been.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct People {
    pub accounts: Vec<Account>,
    /// Names only. Their passwords stay where they are.
    pub wireless: Vec<KnownNetwork>,
    /// What the PC has talked to in its own network. It doesn't search for this.
    pub neighbours: Vec<Neighbour>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// What they sign in with.
    pub name: String,
    pub full_name: String,
    pub is_admin: bool,
    /// Nobody can sign in with it.
    pub is_off: bool,
    pub last_sign_in: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownNetwork {
    pub name: String,
    pub last_used: Option<Day>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Neighbour {
    pub address: String,
    pub hardware: HardwareAddress,
}

impl SystemReport {
    /// Leaves out what this role may not see.
    pub fn for_role(mut self, role: Role) -> Self {
        if role != Role::Admin {
            self.people = None;
        }
        self
    }

    /// Keeps it small enough to be sent, whatever a PC has. Programs come last, because
    /// only of those there can be very many.
    pub fn within_limits(mut self) -> Self {
        let mut left = LONGEST_LISTS;
        shorten(&mut self.unread, &mut left);
        shorten(&mut self.volumes, &mut left);
        shorten(&mut self.connections, &mut left);
        if let Some(people) = &mut self.people {
            shorten(&mut people.accounts, &mut left);
            shorten(&mut people.wireless, &mut left);
            shorten(&mut people.neighbours, &mut left);
        }
        shorten(&mut self.programs, &mut left);
        self
    }
}

/// Cuts a list off where there is no room for it any more.
fn shorten<T: Serialize>(list: &mut Vec<T>, left: &mut usize) {
    let fits = list.iter().take_while(|entry| {
        let size = crate::encode(entry).map_or(usize::MAX, |bytes| bytes.len());
        let rest = left.checked_sub(size);
        *left = rest.unwrap_or(0);
        rest.is_some()
    });
    let fits = fits.count();
    list.truncate(fits);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_administrators_see_who_uses_a_pc() {
        let report = SystemReport { people: Some(People::default()), ..SystemReport::default() };
        for (role, sees) in [(Role::Viewer, false), (Role::Teacher, false), (Role::Admin, true)] {
            assert_eq!(report.clone().for_role(role).people.is_some(), sees, "{role:?}");
        }
    }

    #[test]
    fn a_full_pc_still_fits_into_one_message() {
        let text = |letter: &str| letter.repeat(100);
        let program = InstalledProgram {
            name: text("n"),
            version: text("v"),
            publisher: text("p"),
            installed: Some((2026, 12, 29)),
            for_one_user: true,
        };
        let volume = Volume { letter: "C:".into(), size: u64::MAX, ..Volume::default() };
        let report = SystemReport {
            programs: vec![program; 5_000],
            volumes: vec![volume; 26],
            ..SystemReport::default()
        };
        let report = report.within_limits();
        assert_eq!(report.volumes.len(), 26);
        assert!((2_000..5_000).contains(&report.programs.len()), "{}", report.programs.len());
        let bytes = crate::encode(&crate::Reply::System(Box::new(report))).unwrap();
        assert!(bytes.len() < crate::frame::Channel::Bulk.max_message(), "{}", bytes.len());
    }
}
