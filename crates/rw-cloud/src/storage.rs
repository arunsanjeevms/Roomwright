//! What all kinds of storage have in common, and how one is set up.

use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use rw_win::web::{Answer, Web, WebError, is_safe};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{
    Secret,
    azure::Azure,
    dav::WebDav,
    ftps::Ftps,
    s3::{S3, Signer},
    sftp::{ServerKey, Sftp, host_and_port, known_server},
    words::{element, short},
};

/// Hears how many bytes are on their way. By returning `false`, it stops everything.
pub type Watch<'a> = &'a dyn Fn(u64) -> bool;

/// How long to wait before something is tried again that may just have been bad luck.
const PAUSES: [Duration; 2] = [Duration::from_millis(500), Duration::from_secs(3)];
const STEP: Duration = Duration::from_millis(50);

const GOOGLE: &str = "https://storage.googleapis.com";

/// A file, and where it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parcel {
    pub from: PathBuf,
    /// The path on the other side, folder by folder.
    pub to: Vec<String>,
}

/// A place where files can go. Whoever sends has to wait, so this belongs on a thread of
/// its own.
pub trait Storage: Send + Sync {
    /// Sends one file to this path, whose folders are made if needed. A file that is
    /// there already is replaced.
    fn send(&self, file: &Path, to: &[String], watch: Watch<'_>) -> Result<(), SendError>;
    fn delete(&self, to: &[String]) -> Result<(), SendError>;

    /// Sends several files. Some places are much faster at that than one by one.
    fn send_all(&self, parcels: &[Parcel], watch: Watch<'_>) -> Result<(), SendError> {
        let mut before = 0;
        for Parcel { from, to } in parcels {
            let length = std::fs::metadata(from).map_err(SendError::File)?.len();
            self.send(from, to, &|sent| watch(before + sent))?;
            before += length;
        }
        Ok(())
    }

    /// Sends a small file into this folder and takes it away again.
    fn try_out(&self, folder: &[String]) -> Result<(), SendError> {
        let file = tempfile::NamedTempFile::new().map_err(SendError::File)?.into_temp_path();
        std::fs::write(&file, "Roomwright can save recordings here.\r\n")
            .map_err(SendError::File)?;
        let to = [folder, &["Roomwright test.txt".to_owned()]].concat();
        self.send(&file, &to, &|_| true)?;
        // Some keys may only add files, which is even safer.
        let _ = self.delete(&to);
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SendError {
    #[error(transparent)]
    Web(#[from] WebError),
    #[error("{}", explain(*status, words))]
    Refused { status: u16, words: String },
    #[error("the server's answer isn't what this kind of storage says")]
    NotUnderstood,
    /// In the words of whoever says it.
    #[error("{0}")]
    Said(String),
    #[error(
        "\"{0}\" isn't on this PC. It comes with \"OpenSSH Client\", an optional feature of Windows"
    )]
    NoProgram(String),
    #[error("the file changed while it was sent")]
    Changed,
    #[error("the file can't be read: {0}")]
    File(io::Error),
}

impl SendError {
    /// Whether it may well work a moment later.
    fn is_bad_luck(&self) -> bool {
        match self {
            Self::Web(error) => {
                matches!(error, WebError::TimedOut | WebError::BrokeOff | WebError::Unreachable)
            }
            Self::Refused { status, .. } => matches!(status, 408 | 429 | 500 | 502..=504),
            _ => false,
        }
    }

    /// Whether only this file is the problem, and others may still arrive.
    pub fn is_about_the_file(&self) -> bool {
        match self {
            Self::Changed | Self::File(_) | Self::Web(WebError::File(_)) => true,
            Self::Refused { status, .. } => matches!(status, 400 | 409 | 411..=422 | 431),
            Self::Web(_) | Self::NotUnderstood | Self::Said(_) | Self::NoProgram(_) => false,
        }
    }

    pub fn was_stopped(&self) -> bool {
        matches!(self, Self::Web(WebError::Stopped))
    }
}

/// What an answer means that isn't a yes.
fn explain(status: u16, words: &str) -> String {
    let meaning = match status {
        300..=399 => "the server says that this has moved, so the address or region is wrong",
        401 | 403 => "the server doesn't accept the key or password, or it isn't allowed enough",
        404 => "the server doesn't know this place",
        407 => "the proxy wants a password, which isn't possible here",
        408 | 429 => "the server is too busy",
        413 => "the file is too large for the server",
        507 => "there's no room left on the server",
        500..=599 => "the server has a problem",
        _ => "the server refused it",
    };
    if words.is_empty() { format!("{meaning} ({status})") } else { format!("{meaning}: {words}") }
}

pub(crate) fn refused(answer: &Answer) -> SendError {
    let text = answer.text();
    let words = element(&text, "Message").or_else(|| element(&text, "message"));
    let words = words.or_else(|| element(&text, "Code")).unwrap_or_default();
    // Joining parts may fail with a status that sounds good.
    let status = if answer.is_good() { 500 } else { answer.status };
    SendError::Refused { status, words: short(&words) }
}

/// Tries something again after a pause if it only failed by bad luck.
pub(crate) fn patiently<T>(
    watch: Watch<'_>,
    try_it: impl Fn() -> Result<T, SendError>,
) -> Result<T, SendError> {
    for pause in PAUSES {
        match try_it() {
            Err(error) if error.is_bad_luck() => {}
            result => return result,
        }
        let end = Instant::now() + pause;
        while Instant::now() < end {
            if !watch(0) {
                return Err(WebError::Stopped.into());
            }
            thread::sleep(STEP);
        }
    }
    try_it()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StorageKind {
    /// Amazon, and everything that is compatible with it.
    S3,
    Google,
    Azure,
    WebDav,
    Sftp,
    /// FTP with encryption.
    Ftps,
}

/// Where recordings are sent, as somebody has filled it in. The secret isn't here.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StorageSettings {
    pub kind: Option<StorageKind>,
    /// Google always has the same.
    pub address: String,
    /// Only S3 has regions, and most of them can be told from the address.
    pub region: String,
    pub bucket: String,
    /// The name of an account or of a key.
    pub user: String,
    pub folder: String,
    /// For SFTP, instead of a password.
    pub key_file: Option<PathBuf>,
    /// By which an SFTP server is known, once somebody has confirmed it.
    pub server_key: String,
    /// In kilobytes per second.
    pub fastest: Option<u32>,
}

/// What is wrong with the settings.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Problem {
    #[error("Where recordings go hasn't been chosen.")]
    NoKind,
    #[error("The address is missing.")]
    NoAddress,
    #[error("This isn't an address: {0}")]
    BadAddress(String),
    #[error("The address has to begin with https://, or anyone on the way could read along.")]
    NotSecure,
    #[error("Only the name of the server belongs into the address. The bucket has its own field.")]
    AddressHasPath,
    #[error("The address has to end with the name of the container.")]
    NoContainer,
    #[error("The name of the bucket is missing.")]
    NoBucket,
    #[error("A bucket can't have this name.")]
    BadBucket,
    #[error("The name of the database is missing.")]
    NoDatabase,
    #[error("The account or key ID is missing.")]
    NoUser,
    #[error("The name of the account can't have this in it: {0}")]
    BadUser(char),
    #[error("The password or secret key is missing.")]
    NoSecret,
    /// Not a mistake, but somebody has to look at the key first.
    #[error("Nobody has confirmed yet that this is the right server.")]
    UnknownServer,
    #[error("This isn't a shared access signature. It has the letters \"sig=\" in it.")]
    BadPermission,
    #[error("A folder can't be called \".\" or \"..\", or have quotation marks in it.")]
    BadFolder,
    #[error("Windows can't get ready to send anything: {0}")]
    Windows(String),
}

impl StorageSettings {
    /// Takes spaces away that came along with copying, and a permission out of the
    /// address, so that no secret is saved with the settings.
    pub fn tidy(&mut self, secret: &mut Secret) {
        for text in [
            &mut self.address,
            &mut self.region,
            &mut self.bucket,
            &mut self.user,
            &mut self.folder,
        ] {
            *text = text.trim().to_owned();
        }
        let trimmed = secret.text().trim();
        if trimmed.len() != secret.text().len() {
            *secret = Secret::new(trimmed);
        }
        if self.kind != Some(StorageKind::Azure) {
            return;
        }
        // Azure shows both in one line, and that may end up in either field.
        if let Some((address, permission)) = self.address.split_once('?') {
            *secret = Secret::new(permission);
            self.address = address.to_owned();
        } else if let Some((address, permission)) = secret.text().split_once('?') {
            if self.address.is_empty() {
                self.address = address.to_owned();
            }
            *secret = Secret::new(permission);
        }
    }

    /// Which server gets to see the secret, and whose it is. A secret is only used as
    /// long as this stays the same.
    pub fn purpose(&self) -> String {
        let address = if self.kind == Some(StorageKind::Google) { GOOGLE } else { &self.address };
        format!("{:?}\n{address}\n{}", self.kind, self.user)
    }

    /// Where it is, short enough for people.
    pub fn place(&self) -> String {
        match self.kind {
            Some(StorageKind::S3 | StorageKind::Google) => self.bucket.clone(),
            Some(StorageKind::Azure) => {
                let path = self.address.trim_end_matches('/');
                path.rsplit('/').next().unwrap_or_default().to_owned()
            }
            _ => {
                let host = self.address.split("://").last().unwrap_or_default();
                host.split('/').next().unwrap_or_default().to_owned()
            }
        }
    }

    /// The parts of the path to the folder for recordings.
    pub fn folders(&self) -> Result<Vec<String>, Problem> {
        let parts = self.folder.split(['/', '\\']).map(str::trim).filter(|part| !part.is_empty());
        let parts: Vec<_> = parts.map(str::to_owned).collect();
        let has_odd = |part: &String| part.contains(|c: char| c == '"' || c.is_control());
        let is_odd = parts.iter().any(|part| part == "." || part == ".." || has_odd(part));
        if is_odd { Err(Problem::BadFolder) } else { Ok(parts) }
    }
}

/// Gets ready to send files to the place that the settings describe. `asker` is a program
/// that begins with [`answer_if_asked`](crate::answer_if_asked).
pub fn open_storage(
    settings: &StorageSettings,
    secret: &Secret,
    asker: &Path,
) -> Result<Arc<dyn Storage>, Problem> {
    let kind = settings.kind.ok_or(Problem::NoKind)?;
    settings.folders()?;
    let from_top = settings.folder.starts_with(['/', '\\']);
    let fastest = settings.fastest.map(|speed| speed.max(1));
    let web = || Web::new().map_err(|error| Problem::Windows(error.to_string()));
    let has_user = || if settings.user.is_empty() { Err(Problem::NoUser) } else { Ok(()) };
    let has_secret = || if secret.is_empty() { Err(Problem::NoSecret) } else { Ok(()) };
    let storage: Arc<dyn Storage> = match kind {
        StorageKind::S3 | StorageKind::Google => {
            let is_google = kind == StorageKind::Google;
            let server = if is_google { GOOGLE } else { &settings.address };
            let mut server = web_address(server)?;
            if server.path() != "/" || server.query().is_some() {
                return Err(Problem::AddressHasPath);
            }
            check_bucket(&settings.bucket)?;
            let host = server.host_str().unwrap_or_default().to_owned();
            // Amazon also shows addresses that begin with the bucket.
            if let Some(rest) = host.strip_prefix(&format!("{}.", settings.bucket)) {
                server.set_host(Some(rest)).map_err(|_| Problem::BadAddress(host.clone()))?;
            }
            has_user()?;
            has_secret()?;
            let host = server.host_str().unwrap_or_default();
            let region = if is_google { "auto" } else { settings.region.as_str() };
            let region = if region.is_empty() { region_of(host) } else { region.to_owned() };
            let signer = Signer { key: settings.user.clone(), secret: secret.clone(), region };
            Arc::new(S3::new(web()?, server, settings.bucket.clone(), signer))
        }
        StorageKind::Azure => {
            let container = web_address(&settings.address)?;
            if container.path().trim_matches('/').is_empty() {
                return Err(Problem::NoContainer);
            }
            has_secret()?;
            let is_plain = secret.text().bytes().all(|byte| matches!(byte, b'!'..=b'~'));
            if !secret.text().contains("sig=") || !is_plain || secret.text().contains('#') {
                return Err(Problem::BadPermission);
            }
            Arc::new(Azure::new(web()?, container, secret.clone()))
        }
        StorageKind::WebDav => {
            let root = web_address(&settings.address)?;
            has_user()?;
            has_secret()?;
            Arc::new(WebDav::new(web()?, root, settings.user.clone(), secret.clone()))
        }
        StorageKind::Sftp => {
            let (host, port) = host_and_port(&settings.address, 22)?;
            has_user()?;
            // It stands at the beginning, where OpenSSH would take it for an option.
            if settings.user.starts_with('-') {
                return Err(Problem::BadUser('-'));
            }
            if settings.key_file.is_none() {
                has_secret()?;
            }
            let key = ServerKey::read(&settings.server_key).ok_or(Problem::UnknownServer)?;
            let known = known_server(&key).map_err(|error| Problem::Windows(error.to_string()))?;
            let (user, secret) = (settings.user.clone(), secret.clone());
            let (key_file, asker) = (settings.key_file.clone(), asker.to_owned());
            return Ok(Arc::new(Sftp {
                host,
                port,
                user,
                secret,
                key_file,
                known,
                from_top,
                fastest,
                asker,
            }));
        }
        StorageKind::Ftps => {
            let (host, port) = host_and_port(&settings.address, 21)?;
            has_user()?;
            if settings.user.contains(':') {
                return Err(Problem::BadUser(':'));
            }
            has_secret()?;
            let (user, password) = (settings.user.clone(), secret.clone());
            return Ok(Arc::new(Ftps { host, port, user, password, from_top, fastest }));
        }
    };
    Ok(match fastest {
        Some(fastest) => Arc::new(Slowed { storage, fastest }),
        None => storage,
    })
}

/// Leaves some of the line to others. The programs for SFTP and FTP do that themselves.
struct Slowed {
    storage: Arc<dyn Storage>,
    /// In kilobytes per second.
    fastest: u32,
}

impl Storage for Slowed {
    fn send(&self, file: &Path, to: &[String], watch: Watch<'_>) -> Result<(), SendError> {
        let start = Instant::now();
        let slowly = |sent: u64| {
            let due = Duration::from_secs_f64(sent as f64 / (f64::from(self.fastest) * 1024.0));
            loop {
                let is_wanted = watch(sent);
                let left = due.saturating_sub(start.elapsed());
                if left.is_zero() || !is_wanted {
                    return is_wanted;
                }
                thread::sleep(left.min(STEP));
            }
        };
        self.storage.send(file, to, &slowly)
    }

    fn delete(&self, to: &[String]) -> Result<(), SendError> {
        self.storage.delete(to)
    }
}

/// Reads an address as people write it. Without a beginning, it gets the safe one.
pub(crate) fn web_address(text: &str) -> Result<Url, Problem> {
    if text.is_empty() {
        return Err(Problem::NoAddress);
    }
    let full = if text.contains("://") { text.to_owned() } else { format!("https://{text}") };
    let bad = || Problem::BadAddress(short(text));
    let mut address = Url::parse(&full).map_err(|_| bad())?;
    if !address.has_host() || !address.username().is_empty() || address.password().is_some() {
        return Err(bad());
    }
    address.set_fragment(None);
    if is_safe(&address) { Ok(address) } else { Err(Problem::NotSecure) }
}

fn check_bucket(name: &str) -> Result<(), Problem> {
    let is_allowed =
        |byte| matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_');
    match name {
        "" => Err(Problem::NoBucket),
        "." | ".." => Err(Problem::BadBucket),
        // Google allows longer ones with dots in them.
        _ if name.len() <= 222 && name.bytes().all(is_allowed) => Ok(()),
        _ => Err(Problem::BadBucket),
    }
}

/// Most providers have the region in their address, such as "s3.eu-west-2.amazonaws.com".
fn region_of(host: &str) -> String {
    let parts: Vec<_> = host.split('.').collect();
    let region = match parts[..] {
        ["s3", "dualstack", region, ..] | ["s3", region, _, _, ..] => region,
        [region, "digitaloceanspaces", _] | [region, "linodeobjects", _] => region,
        [.., "r2", "cloudflarestorage", _] => "auto",
        _ => "us-east-1",
    };
    region.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(kind: StorageKind) -> StorageSettings {
        StorageSettings {
            kind: Some(kind),
            address: "https://s3.eu-west-2.amazonaws.com".into(),
            bucket: "hill-school".into(),
            user: "KEY1".into(),
            folder: "Roomwright/Room 12".into(),
            ..StorageSettings::default()
        }
    }

    fn problem(settings: &StorageSettings, secret: &str) -> Option<Problem> {
        open_storage(settings, &Secret::new(secret), Path::new("asker.exe")).err()
    }

    #[test]
    fn whatever_is_missing_or_wrong_is_named() {
        let good = settings(StorageKind::S3);
        assert_eq!(problem(&good, "secret"), None);
        assert_eq!(problem(&good, ""), Some(Problem::NoSecret));
        assert_eq!(problem(&StorageSettings::default(), "s"), Some(Problem::NoKind));
        let with = |change: &dyn Fn(&mut StorageSettings)| {
            let mut settings = good.clone();
            change(&mut settings);
            problem(&settings, "secret")
        };
        assert_eq!(with(&|it| it.address.clear()), Some(Problem::NoAddress));
        assert_eq!(with(&|it| it.address = "s3.wasabisys.com".into()), None);
        for text in ["http://s3.example.com", "ftp://s3.example.com"] {
            assert_eq!(with(&|it| it.address = text.into()), Some(Problem::NotSecure));
        }
        for text in ["https://", "https://a b", "https://me:pass@s3.example.com"] {
            let problem = with(&|it| it.address = text.into());
            assert!(matches!(problem, Some(Problem::BadAddress(_))), "{text}: {problem:?}");
        }
        let long = "https://s3.example.com/hill-school";
        assert_eq!(with(&|it| it.address = long.into()), Some(Problem::AddressHasPath));
        assert_eq!(with(&|it| it.bucket.clear()), Some(Problem::NoBucket));
        assert_eq!(with(&|it| it.bucket = "hill/school".into()), Some(Problem::BadBucket));
        assert_eq!(with(&|it| it.user.clear()), Some(Problem::NoUser));
        assert_eq!(with(&|it| it.folder = "a/../b".into()), Some(Problem::BadFolder));
        assert_eq!(good.folders().unwrap(), ["Roomwright", "Room 12"]);

        assert_eq!(good.place(), "hill-school");
        let dav = StorageSettings {
            address: "https://cloud.hill.example/remote.php/dav".into(),
            ..settings(StorageKind::WebDav)
        };
        assert_eq!(dav.place(), "cloud.hill.example");

        let google = StorageSettings { address: String::new(), ..settings(StorageKind::Google) };
        assert_eq!(problem(&google, "secret"), None);
        let azure = StorageSettings {
            address: "https://hill.blob.core.windows.net/".into(),
            user: String::new(),
            ..settings(StorageKind::Azure)
        };
        assert_eq!(problem(&azure, "sv=1&sig=a"), Some(Problem::NoContainer));
        let azure = StorageSettings { address: format!("{}films", azure.address), ..azure };
        assert_eq!(problem(&azure, "sv=1&sig=a"), None);
        assert_eq!(problem(&azure, "accountkey=="), Some(Problem::BadPermission));
    }

    #[test]
    fn no_permission_stays_in_the_address() {
        let address = "https://hill.blob.core.windows.net/films";
        let permission = "sv=2024-11-04&sr=c&sp=cw&sig=ab%2Fc%3D";
        let whole = format!(" {address}?{permission} ");
        for (typed, secret) in [(whole.as_str(), ""), ("", whole.as_str()), (address, permission)] {
            let mut settings =
                StorageSettings { address: typed.into(), ..settings(StorageKind::Azure) };
            let mut secret = Secret::new(secret);
            settings.tidy(&mut secret);
            assert_eq!((settings.address.as_str(), secret.text()), (address, permission));
        }
    }

    #[test]
    fn regions_are_told_from_addresses() {
        for (host, region) in [
            ("s3.eu-west-2.amazonaws.com", "eu-west-2"),
            ("s3.dualstack.ap-south-1.amazonaws.com", "ap-south-1"),
            ("s3.amazonaws.com", "us-east-1"),
            ("s3.eu-central-003.backblazeb2.com", "eu-central-003"),
            ("fra1.digitaloceanspaces.com", "fra1"),
            ("0123abc.r2.cloudflarestorage.com", "auto"),
            ("minio.hill.example", "us-east-1"),
        ] {
            assert_eq!(region_of(host), region, "{host}");
        }
    }

    #[test]
    fn refusals_are_explained() {
        let answer = Answer {
            status: 403,
            body: b"<Error><Code>SignatureDoesNotMatch</Code><Message>No.</Message></Error>".into(),
            ..Answer::default()
        };
        let error = refused(&answer);
        assert!(error.to_string().ends_with("or it isn't allowed enough: No."), "{error}");
        assert!(!error.is_about_the_file() && !error.is_bad_luck());
        let error = refused(&Answer { status: 413, ..Answer::default() });
        assert_eq!(error.to_string(), "the file is too large for the server (413)");
        assert!(error.is_about_the_file());
    }

    #[test]
    fn a_secret_stays_out_of_logs() {
        assert_eq!(format!("{:?}", Secret::new("hunter2")), "Secret(…)");
        let s3 = Signer { key: "a".into(), secret: Secret::new("hunter2"), region: "b".into() };
        assert!(!format!("{s3:?}").contains("hunter2"));
    }
}
