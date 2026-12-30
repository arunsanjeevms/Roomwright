use rw_link::{EnrolmentFile, Token};
use rw_proto::{PublicKey, Role, SiteDetail};
use serde::{Deserialize, Serialize};

/// Where a student PC waits for its console, unless changed at install.
pub const DEFAULT_PORT: u16 = 47800;

/// A console this PC accepts, and what it may do here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrolledConsole {
    pub key: PublicKey,
    pub name: String,
    pub school: String,
    pub role: Role,
    /// Where to reach the console, if this PC has to be the one that connects.
    #[serde(default)]
    pub addresses: Vec<String>,
    /// Whether it may have this PC note the address and title of each web page.
    #[serde(default)]
    pub may_note_pages: bool,
    /// Whether it may ask the student to switch the camera on.
    #[serde(default)]
    pub may_ask_for_camera: bool,
    /// Tells whether an enrolment file is the one that was used last.
    #[serde(default)]
    pub used: Option<String>,
    /// Kept only until the console has recorded this PC, then deleted.
    #[serde(default)]
    pub token: Option<Token>,
}

impl From<EnrolmentFile> for EnrolledConsole {
    fn from(file: EnrolmentFile) -> Self {
        Self {
            key: file.console_key,
            name: file.console_name,
            school: file.school,
            role: file.role,
            addresses: file.console_addresses,
            may_note_pages: file.may_note_pages,
            may_ask_for_camera: file.may_ask_for_camera,
            used: Some(file.token.fingerprint()),
            token: Some(file.token),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StudentSettings {
    pub port: u16,
    /// Whether everybody who works here over Remote Desktop is on the network like a PC
    /// of their own. Unless this says so, Windows knows whether it is there for many.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workplaces: Option<bool>,
    pub consoles: Vec<EnrolledConsole>,
}

impl Default for StudentSettings {
    fn default() -> Self {
        Self { port: DEFAULT_PORT, workplaces: None, consoles: Vec::new() }
    }
}

impl StudentSettings {
    pub fn console(&self, key: &PublicKey) -> Option<&EnrolledConsole> {
        self.consoles.iter().find(|console| console.key == *key)
    }

    /// Adds a console, or replaces it when its enrolment file is installed again.
    pub fn enrol(&mut self, console: EnrolledConsole) {
        self.consoles.retain(|existing| existing.key != console.key);
        self.consoles.push(console);
    }

    /// Whether this very file was used here before.
    pub fn has_used(&self, file: &EnrolmentFile) -> bool {
        let used = self.console(&file.console_key).and_then(|console| console.used.as_ref());
        used == Some(&file.token.fingerprint())
    }

    /// The most that this PC may note about websites.
    pub fn most_site_detail(&self) -> SiteDetail {
        let is_allowed = |it: &EnrolledConsole| it.may_note_pages && it.role.allows(Role::Admin);
        if self.consoles.iter().any(is_allowed) { SiteDetail::Pages } else { SiteDetail::Names }
    }

    /// Everyone who can read notes about how this PC is used.
    pub fn note_readers(&self) -> Vec<String> {
        let readers = self.consoles.iter().filter(|console| console.role.allows(Role::Teacher));
        readers.map(|console| console.name.clone()).collect()
    }

    /// Forgets a console's token. Returns whether anything changed.
    pub fn confirm(&mut self, key: &PublicKey) -> bool {
        self.consoles
            .iter_mut()
            .find(|console| console.key == *key)
            .is_some_and(|console| console.token.take().is_some())
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;

    fn console(id: u8, role: Role) -> EnrolledConsole {
        EnrolledConsole {
            key: PublicKey([id; 32]),
            name: format!("Room {id}"),
            school: "Hill Road".into(),
            role,
            addresses: vec![],
            may_note_pages: false,
            may_ask_for_camera: false,
            used: None,
            token: Some(Token::generate().unwrap()),
        }
    }

    #[test]
    fn a_file_is_known_again_after_it_was_used() {
        let file = |id| {
            let expires = Timestamp::UNIX_EPOCH;
            EnrolmentFile::new("Hill Road", "Room 1", PublicKey([id; 32]), Role::Admin, expires)
                .unwrap()
        };
        let (first, second) = (file(1), file(1));
        let mut settings = StudentSettings::default();
        assert!(!settings.has_used(&first));
        settings.enrol(first.clone().into());
        settings.confirm(&first.console_key);
        assert!(settings.has_used(&first) && !settings.has_used(&second));
        assert!(!settings.has_used(&file(2)));
        settings.enrol(second.clone().into());
        assert!(settings.has_used(&second) && !settings.has_used(&first));
    }

    #[test]
    fn enrolling_again_replaces_the_old_role() {
        let mut settings = StudentSettings::default();
        settings.enrol(console(1, Role::Admin));
        settings.enrol(console(2, Role::Teacher));
        settings.enrol(console(1, Role::Viewer));
        assert_eq!(settings.consoles.len(), 2);
        assert_eq!(settings.console(&PublicKey([1; 32])).unwrap().role, Role::Viewer);
        assert!(settings.console(&PublicKey([9; 32])).is_none());
    }

    #[test]
    fn only_an_administrator_brought_in_as_one_may_note_pages() {
        let mut settings = StudentSettings::default();
        assert_eq!(settings.most_site_detail(), SiteDetail::Names);
        settings.enrol(EnrolledConsole { may_note_pages: true, ..console(1, Role::Teacher) });
        settings.enrol(console(2, Role::Admin));
        settings.enrol(console(3, Role::Viewer));
        assert_eq!(settings.most_site_detail(), SiteDetail::Names);
        assert_eq!(settings.note_readers(), ["Room 1", "Room 2"]);
        settings.enrol(EnrolledConsole { may_note_pages: true, ..console(2, Role::Admin) });
        assert_eq!(settings.most_site_detail(), SiteDetail::Pages);
    }

    #[test]
    fn a_token_is_dropped_once_confirmed() {
        let mut settings = StudentSettings::default();
        settings.enrol(console(1, Role::Teacher));
        assert!(settings.confirm(&PublicKey([1; 32])));
        assert!(!settings.confirm(&PublicKey([1; 32])));
        assert!(!settings.confirm(&PublicKey([2; 32])));
        assert_eq!(settings.consoles[0].token, None);
    }
}
