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
