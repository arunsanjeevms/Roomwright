//! SFTP, with the program that Windows brings along for it.
//!
//! The server's key is checked every time. A teacher has confirmed it once, and if the
//! server ever shows another one, nothing is sent.

use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs,
    io::Write,
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    time::Duration,
};

use data_encoding::{BASE64, BASE64_NOPAD};
use tempfile::TempPath;

use crate::{
    Problem, Secret, SendError,
    program::{Finished, of_windows, run},
    storage::{Parcel, Storage, Watch},
    words::{sha256, short},
};

/// Where the answer to a question for a password waits.
const ANSWER: &str = "ROOMWRIGHT_ANSWER";
/// The name that the server has in our list of known ones.
const SERVER: &str = "roomwright-storage";
/// What OpenSSH says if the connection was the problem, not a file.
const NO_CONNECTION: i32 = 255;
const PATIENCE: Duration = Duration::from_secs(10);

/// OpenSSH starts a program to ask for a password. This is what that program has to call
/// first: it hands the password over and returns `true`, and then the program should end.
pub fn answer_if_asked() -> bool {
    let Some(answer) = std::env::var_os(ANSWER) else { return false };
    let mut answer = zeroize::Zeroizing::new(answer.to_string_lossy().into_owned());
    answer.push('\n');
    let mut output = std::io::stdout().lock();
    let _ = output.write_all(answer.as_bytes()).and_then(|()| output.flush());
    true
}

/// The key by which a server is known, as OpenSSH writes it: "ssh-ed25519 AAAA…".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerKey(pub String);

impl ServerKey {
    /// Reads what somebody confirmed earlier.
    pub fn read(text: &str) -> Option<Self> {
        let (kind, key) = text.split_once(' ')?;
        let is_plain = kind.bytes().all(|b| b.is_ascii_alphanumeric() || b"-@.".contains(&b));
        let is_key = is_plain && BASE64.decode(key.as_bytes()).is_ok_and(|key| key.len() > 16);
        is_key.then(|| Self(text.to_owned()))
    }

    /// The short form that people compare, like "SHA256:…".
    pub fn fingerprint(&self) -> String {
        let key = self.0.split(' ').nth(1).unwrap_or_default();
        let bytes = BASE64.decode(key.as_bytes()).unwrap_or_default();
        format!("SHA256:{}", BASE64_NOPAD.encode(&sha256(&bytes)))
    }
}

/// Splits "sftp.school.example:2222" into its name and port.
pub(crate) fn host_and_port(text: &str, usual: u16) -> Result<(String, u16), Problem> {
    let bad = || Problem::BadAddress(short(text));
    if text.is_empty() {
        return Err(Problem::NoAddress);
    }
    let (host, port) = match text.rsplit_once(':') {
        // More colons mean an IPv6 address, which has brackets if a port follows.
        Some((host, port)) if !host.contains(':') || host.ends_with(']') => {
            (host, port.parse().map_err(|_| bad())?)
        }
        _ => (text, usual),
    };
    let host = host.trim_matches(['[', ']']);
    let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b".-_:%".contains(&byte);
    if host.is_empty() || host.starts_with('-') || !host.bytes().all(is_plain) || port == 0 {
        return Err(bad());
    }
    Ok((host.to_owned(), port))
}

/// Asks a server for its key. Whether it's the right one, only a person can tell.
pub fn ask_for_key(address: &str) -> Result<ServerKey, SendError> {
    let (host, port) =
        host_and_port(address.trim(), 22).map_err(|error| SendError::Said(error.to_string()))?;
    // The program tries every kind of key by itself, which takes long if nobody is there.
    let mut places = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|_| SendError::Said("no server with that name was found".into()))?;
    if !places.any(|place| TcpStream::connect_timeout(&place, PATIENCE).is_ok()) {
        return Err(SendError::Said("the server can't be reached".into()));
    }
    let arguments =
        ["-T", "10", "-t", "ed25519,ecdsa,rsa", "-p", &port.to_string(), &host].map(str::to_owned);
    let keys = run(&of_windows(r"OpenSSH\ssh-keyscan.exe"), &arguments, &[], "", &|_| true)?;
    let mut found: Vec<_> = keys
        .output
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| ServerKey::read(line.split_once(' ')?.1.trim()))
        .collect();
    found.sort_by_key(|key| (!key.0.starts_with("ssh-ed25519"), !key.0.starts_with("ecdsa")));
    found.into_iter().next().ok_or_else(|| explain(&keys))
}

pub(crate) struct Sftp {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) user: String,
    /// The password, or what a key file is locked with.
    pub(crate) secret: Secret,
    pub(crate) key_file: Option<PathBuf>,
    /// Holds the server's key.
    pub(crate) known: TempPath,
    /// Begins at the top of the server instead of the user's own folder.
    pub(crate) from_top: bool,
    /// In kilobytes per second.
    pub(crate) fastest: Option<u32>,
    /// The program that calls [`answer_if_asked`].
    pub(crate) asker: PathBuf,
}

/// Writes the only server that is known into a file for OpenSSH.
pub(crate) fn known_server(key: &ServerKey) -> std::io::Result<TempPath> {
    let mut file = tempfile::Builder::new().prefix("roomwright-").tempfile()?;
    writeln!(file, "{SERVER} {}", key.0)?;
    Ok(file.into_temp_path())
}

/// Puts a path into quotes. Its parts have none in them.
fn quoted(path: &str) -> String {
    format!("\"{path}\"")
}

impl Sftp {
    fn path(&self, to: &[String]) -> String {
        format!("{}/{}", if self.from_top { "" } else { "." }, to.join("/"))
    }

    fn arguments(&self) -> Vec<String> {
        // OpenSSH fills something in where it finds a percent sign.
        let written =
            |path: &Path| path.display().to_string().replace('\\', "/").replace('%', "%%");
        let known = written(&self.known);
        let mut arguments: Vec<_> =
            ["-F", "none", "-P", &self.port.to_string()].map(str::to_owned).into();
        if let Some(speed) = self.fastest {
            // It counts in kilobits.
            arguments.extend(["-l".to_owned(), speed.saturating_mul(8).to_string()]);
        }
        let mut options = vec![
            // "-b" below would switch passwords off. What comes first counts.
            "BatchMode=no".to_owned(),
            "StrictHostKeyChecking=yes".to_owned(),
            format!("HostKeyAlias={SERVER}"),
            format!("UserKnownHostsFile=\"{known}\""),
            "GlobalKnownHostsFile=none".to_owned(),
            "UpdateHostKeys=no".to_owned(),
            "IdentityAgent=none".to_owned(),
            "IdentitiesOnly=yes".to_owned(),
            "NumberOfPasswordPrompts=1".to_owned(),
            "ConnectTimeout=15".to_owned(),
            "ServerAliveInterval=15".to_owned(),
            "ServerAliveCountMax=4".to_owned(),
        ];
        match &self.key_file {
            Some(file) => {
                options.push(format!("IdentityFile=\"{}\"", written(file)));
                options.push("PreferredAuthentications=publickey".to_owned());
            }
            None => {
                options.push("PreferredAuthentications=password,keyboard-interactive".to_owned());
                options.push("PubkeyAuthentication=no".to_owned());
            }
        }
        arguments.extend(options.into_iter().flat_map(|option| ["-o".to_owned(), option]));
        let host =
            if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        arguments.extend(["-b".to_owned(), "-".to_owned(), format!("{}@{host}", self.user)]);
        arguments
    }

    fn run(&self, orders: &str, watch: Watch<'_>) -> Result<(), SendError> {
        let surroundings: [(&str, &OsStr); 4] = [
            ("SSH_ASKPASS", self.asker.as_os_str()),
            ("SSH_ASKPASS_REQUIRE", OsStr::new("force")),
            ("DISPLAY", OsStr::new(":0")),
            (ANSWER, OsStr::new(self.secret.text())),
        ];
        let program = of_windows(r"OpenSSH\sftp.exe");
        let finished = run(&program, &self.arguments(), &surroundings, orders, watch)?;
        if finished.is_good() { Ok(()) } else { Err(explain(&finished)) }
    }
}

impl Storage for Sftp {
    fn send(&self, file: &Path, to: &[String], watch: Watch<'_>) -> Result<(), SendError> {
        self.send_all(&[Parcel { from: file.to_owned(), to: to.to_vec() }], watch)
    }

    /// Signing in takes longer than most files, so all of them share one connection.
    fn send_all(&self, parcels: &[Parcel], watch: Watch<'_>) -> Result<(), SendError> {
        let (mut orders, mut length) = (String::new(), 0);
        let mut folders = BTreeSet::new();
        for Parcel { from, to } in parcels {
            length += fs::metadata(from).map_err(SendError::File)?.len();
            for depth in 1..to.len() {
                let folder = self.path(&to[..depth]);
                // Orders that begin with a minus may fail: it is usually there already.
                if folders.insert(folder.clone()) {
                    orders += &format!("-mkdir {}\n", quoted(&folder));
                }
            }
            let from = quoted(&from.display().to_string().replace('\\', "/"));
            let path = self.path(to);
            let (whole, part) = (quoted(&path), quoted(&format!("{path}.part")));
            orders += &format!("put {from} {part}\n-rm {whole}\nrename {part} {whole}\n");
        }
        self.run(&orders, watch)?;
        watch(length);
        Ok(())
    }

    fn delete(&self, to: &[String]) -> Result<(), SendError> {
        self.run(&format!("rm {}\n", quoted(&self.path(to))), &|_| true)
    }
}

/// Puts what OpenSSH complains about into words for everybody.
fn explain(finished: &Finished) -> SendError {
    let complaints = &finished.complaints;
    let has = |text: &str| complaints.contains(text);
    let known = [
        ("Permission denied (", "the server doesn't accept the name, password or key"),
        ("Host key verification failed", OTHER_KEY),
        ("IDENTIFICATION HAS CHANGED", OTHER_KEY),
        ("Could not resolve", "no server with that name was found"),
        ("Connection refused", "the server can't be reached"),
        ("timed out", "the server can't be reached"),
        ("bad permissions", "others can read the key file, so OpenSSH doesn't use it"),
        ("Bad permissions", "others can read the key file, so OpenSSH doesn't use it"),
        ("No such identity", "the key file isn't there any more"),
        ("incorrect passphrase", "the key file needs another password"),
    ];
    if let Some((_, words)) = known.into_iter().find(|(text, _)| has(text)) {
        return SendError::Said(words.to_owned());
    }
    // Orders that may fail complain as well, but the last one says why it gave up.
    let is_reason = |line: &&str| {
        !line.is_empty() && !line.starts_with("Warning") && !line.starts_with("Connection closed")
    };
    let line = complaints.lines().map(str::trim).rfind(is_reason).unwrap_or_default();
    match (line.is_empty(), finished.code) {
        (true, Some(NO_CONNECTION) | None) => SendError::Said("the connection broke off".into()),
        (true, Some(_)) => SendError::Said("the server didn't answer as expected".into()),
        (false, _) => SendError::Said(format!("the server refused it: {}", short(line))),
    }
}

const OTHER_KEY: &str = "the server shows another key than the one that was confirmed. Somebody \
                         could be pretending to be this server, so nothing was sent";
