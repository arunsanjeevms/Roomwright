use rw_link::{EnrolmentFile, Token};
use rw_proto::{PublicKey, Role};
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
            token: Some(file.token),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StudentSettings {
    pub port: u16,
    pub consoles: Vec<EnrolledConsole>,
}

impl Default for StudentSettings {
    fn default() -> Self {
        Self { port: DEFAULT_PORT, consoles: Vec::new() }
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
    use super::*;

    fn console(id: u8, role: Role) -> EnrolledConsole {
        EnrolledConsole {
            key: PublicKey([id; 32]),
            name: format!("Room {id}"),
            school: "Hill Road".into(),
            role,
            addresses: vec![],
            token: Some(Token::generate().unwrap()),
        }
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
    fn a_token_is_dropped_once_confirmed() {
        let mut settings = StudentSettings::default();
        settings.enrol(console(1, Role::Teacher));
        assert!(settings.confirm(&PublicKey([1; 32])));
        assert!(!settings.confirm(&PublicKey([1; 32])));
        assert!(!settings.confirm(&PublicKey([2; 32])));
        assert_eq!(settings.consoles[0].token, None);
    }
}
