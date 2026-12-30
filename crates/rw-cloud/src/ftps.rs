//! FTP with encryption, with the "curl" that Windows brings along.
//!
//! It gives up before the password is sent if the server doesn't encrypt.

use std::{fs, path::Path};

use crate::{
    Secret, SendError,
    program::{Finished, of_windows, run},
    storage::{Parcel, Storage, Watch},
    words::{escape_path, short},
};

/// Servers that encrypt from the first moment use this port.
const ENCRYPTED: u16 = 990;

pub(crate) struct Ftps {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) user: String,
    pub(crate) password: Secret,
    /// Begins at the top of the server instead of the user's own folder.
    pub(crate) from_top: bool,
    /// In kilobytes per second.
    pub(crate) fastest: Option<u32>,
}

/// One line of the settings that curl reads.
fn line(name: &str, value: &str) -> String {
    let value = value.replace('\\', "\\\\").replace('"', "\\\"");
    // A line of its own would be another setting.
    let value = value.replace(['\r', '\n'], " ");
    format!("{name} = \"{value}\"\n")
}

impl Ftps {
    fn address(&self, to: &[String]) -> String {
        let scheme = if self.port == ENCRYPTED { "ftps" } else { "ftp" };
        let host =
            if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        let top = if self.from_top { "/%2F" } else { "/" };
        let path = escape_path(to.iter().map(String::as_str));
        format!("{scheme}://{host}:{}{top}{path}", self.port)
    }

    /// What is the same for everything.
    fn settings(&self) -> String {
        let user = format!("{}:{}", self.user, self.password.text());
        let mut settings = "silent\nshow-error\nssl-reqd\ntlsv1.2\nssl-revoke-best-effort\n\
                            globoff\nnoproxy = \"*\"\nconnect-timeout = 15\nspeed-limit = 1\n\
                            speed-time = 60\n"
            .to_owned();
        settings += &line("user", &user);
        if let Some(speed) = self.fastest {
            settings += &format!("limit-rate = {speed}k\n");
        }
        settings
    }

    fn run(&self, settings: &str, watch: Watch<'_>) -> Result<(), SendError> {
        // Without the first one, curl would also read the user's own settings. The others
        // come through its input, where no other program sees the password.
        let arguments = ["--disable", "--config", "-"];
        let finished = run(&of_windows("curl.exe"), &arguments, &[], settings, watch)?;
        if finished.is_good() { Ok(()) } else { Err(explain(&finished)) }
    }
}

impl Storage for Ftps {
    fn send(&self, file: &Path, to: &[String], watch: Watch<'_>) -> Result<(), SendError> {
        self.send_all(&[Parcel { from: file.to_owned(), to: to.to_vec() }], watch)
    }

    /// Signing in takes longer than most files, so all of them share one connection.
    fn send_all(&self, parcels: &[Parcel], watch: Watch<'_>) -> Result<(), SendError> {
        let (mut settings, mut length) = (zeroize::Zeroizing::new("fail-early\n".to_owned()), 0);
        for Parcel { from, to } in parcels {
            length += fs::metadata(from).map_err(SendError::File)?.len();
            let Some((name, folder)) = to.split_last() else { return Err(SendError::Changed) };
            let part = [folder, &[format!("{name}.part")]].concat();
            if settings.contains("\nurl") {
                // It forgets everything that was said before.
                settings.push_str("next\n");
            }
            settings.push_str(&self.settings());
            settings.push_str("ftp-create-dirs\n");
            for (name, value) in [
                ("url", self.address(&part)),
                ("upload-file", from.display().to_string()),
                // Afterwards, in the same folder. The star means that it may fail.
                ("quote", format!("-*DELE {name}")),
                ("quote", format!("-RNFR {name}.part")),
                ("quote", format!("-RNTO {name}")),
            ] {
                settings.push_str(&line(name, &value));
            }
        }
        self.run(&settings, watch)?;
        watch(length);
        Ok(())
    }

    fn delete(&self, to: &[String]) -> Result<(), SendError> {
        let Some((name, folder)) = to.split_last() else { return Ok(()) };
        // curl lists the folder, and deletes the file afterwards.
        let address = format!("{}/", self.address(folder).trim_end_matches('/'));
        let mut settings = zeroize::Zeroizing::new(self.settings());
        settings.push_str("list-only\n");
        settings.push_str(&line("url", &address));
        settings.push_str(&line("quote", &format!("-DELE {name}")));
        self.run(&settings, &|_| true)
    }
}

/// Puts what curl says into words for everybody.
fn explain(finished: &Finished) -> SendError {
    let words = match finished.code {
        Some(6) => "no server with that name was found",
        Some(7) => "the server can't be reached",
        Some(9) => "the server doesn't let this account into the folder",
        Some(25 | 70) => "the server doesn't take the file. It may be full or not allow it",
        Some(28) => "the server took too long to answer",
        Some(35 | 64) => "the server doesn't encrypt, so no password was sent",
        Some(60 | 77) => "this PC doesn't trust the server's certificate, so no password was sent",
        Some(67) => "the server doesn't accept the name or password",
        _ => {
            let line = finished.complaints.lines().next().unwrap_or_default();
            // "curl: (55) …"
            let line = line.split_once(") ").map_or(line, |(_, words)| words);
            let line = if line.is_empty() { "without a word" } else { line };
            return SendError::Said(format!("sending failed: {}", short(line)));
        }
    };
    SendError::Said(words.to_owned())
}
