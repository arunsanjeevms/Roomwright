//! The teachers who share this console.
//!
//! Each has a folder with a seating plan, settings, rules, logs and reports. The first
//! one's is the console's own folder, and the others' are inside it. All of them hold the
//! same key, so no student PC has to be enrolled again for a new teacher. A password
//! locks a teacher's copy of the key, and without the key nothing connects.

use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use jiff::Timestamp;
use rw_console::ConsoleSettings;
use rw_link::{Identity, LinkError};
use rw_proto::PublicKey;
use rw_record::{KeyError, LockedKey};
use rw_store::{SettingsFile, StoreError};
use rw_win::secrets::{Scope, SecretFile, SecretFileError};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// The one whose folder is the console's own.
pub const FIRST: u32 = 1;
const PURPOSE: &[u8] = b"roomwright console key 1";
const KEY_FILE: &str = "console.rwkey";
const SETTINGS_FILE: &str = "console.toml";
/// What Windows says about a file that another program keeps to itself.
const IN_USE: i32 = 32;

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("that isn't the password")]
    WrongPassword,
    #[error("the key file {} is damaged", .0.display())]
    DamagedKey(PathBuf),
    #[error("this teacher has another key")]
    OtherKey,
    #[error("the first teacher can't be removed")]
    IsFirst,
    #[error(transparent)]
    Secret(#[from] SecretFileError),
    #[error(transparent)]
    Password(#[from] KeyError),
    #[error(transparent)]
    Link(#[from] LinkError),
    #[error(transparent)]
    Settings(#[from] StoreError),
    #[error("{}: {source}", path.display())]
    Folder { path: PathBuf, source: io::Error },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub id: u32,
    pub name: String,
    pub has_password: bool,
}

enum StoredKey {
    Open(Identity),
    Locked { public: PublicKey, key: LockedKey },
}

impl StoredKey {
    fn public(&self) -> PublicKey {
        match self {
            Self::Open(identity) => identity.public(),
            Self::Locked { public, .. } => *public,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Latest {
    teacher: u32,
}

#[derive(Clone, Debug)]
pub struct Profiles {
    root: PathBuf,
}

/// As long as this exists, no other Roomwright opens a console in the same folder.
pub struct Hold {
    _file: File,
}

impl Profiles {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Two consoles with the same key would take each other's place on every student PC.
    /// `None` if there still is one after this time.
    pub fn hold(&self, patience: Duration) -> Result<Option<Hold>, ProfileError> {
        let path = self.root.join("open.lock");
        let end = Instant::now() + patience;
        loop {
            let mut only_mine = OpenOptions::new();
            only_mine.write(true).create(true).truncate(false).share_mode(0);
            match only_mine.open(&path) {
                Ok(file) => return Ok(Some(Hold { _file: file })),
                Err(error) if error.raw_os_error() == Some(IN_USE) => {}
                Err(source) => return Err(ProfileError::Folder { path, source }),
            }
            if Instant::now() >= end {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn others(&self) -> PathBuf {
        self.root.join("Teachers")
    }

    pub fn folder(&self, id: u32) -> PathBuf {
        match id {
            FIRST => self.root.clone(),
            id => self.others().join(id.to_string()),
        }
    }

    fn key_file(&self, id: u32) -> SecretFile {
        SecretFile::new(self.folder(id).join(KEY_FILE), "console identity", Scope::User)
    }

    fn settings_file(&self, id: u32) -> SettingsFile<ConsoleSettings> {
        SettingsFile::new(self.folder(id).join(SETTINGS_FILE))
    }

    fn stored_key(&self, id: u32) -> Result<Option<StoredKey>, ProfileError> {
        let Some(bytes) = self.key_file(id).load()? else { return Ok(None) };
        let damaged = || ProfileError::DamagedKey(self.folder(id).join(KEY_FILE));
        let (first, rest) = bytes.split_first_chunk::<32>().ok_or_else(damaged)?;
        if rest.is_empty() {
            return Ok(Some(StoredKey::Open(Identity::from_private(Zeroizing::new(*first))?)));
        }
        let key = LockedKey::from_bytes(rest).ok_or_else(damaged)?;
        Ok(Some(StoredKey::Locked { public: PublicKey(*first), key }))
    }

    /// Everyone who can sign in here, the first teacher first and then by name.
    pub fn list(&self) -> Result<Vec<Profile>, ProfileError> {
        let mut others = Vec::new();
        for id in self.other_ids()? {
            // The key is written last. Without one, something broke off on the way.
            if let Some(key) = self.stored_key(id)? {
                others.push(self.profile(id, &key)?);
            }
        }
        others.sort_by_key(|profile| (profile.name.to_lowercase(), profile.id));
        let first = match self.stored_key(FIRST)? {
            Some(key) => Some(self.profile(FIRST, &key)?),
            None => None,
        };
        Ok(first.into_iter().chain(others).collect())
    }

    fn other_ids(&self) -> Result<Vec<u32>, ProfileError> {
        let path = self.others();
        let files = match fs::read_dir(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            files => files.map_err(|source| ProfileError::Folder { path, source })?,
        };
        let id = |file: io::Result<fs::DirEntry>| file.ok()?.file_name().to_str()?.parse().ok();
        Ok(files.filter_map(id).filter(|id| *id != FIRST).collect())
    }

    fn profile(&self, id: u32, key: &StoredKey) -> Result<Profile, ProfileError> {
        let name = self.settings_file(id).load()?.value.display_name;
        let name = if name.is_empty() { "Teacher".to_owned() } else { name };
        Ok(Profile { id, name, has_password: matches!(key, StoredKey::Locked { .. }) })
    }

    /// Whoever signed in last.
    pub fn latest(&self) -> u32 {
        let latest = SettingsFile::<Latest>::new(self.root.join("latest.toml")).load();
        latest.map_or(FIRST, |latest| latest.value.teacher)
    }

    pub fn remember(&self, id: u32) {
        let file = SettingsFile::<Latest>::new(self.root.join("latest.toml"));
        // Without it, the first name in the list is marked next time.
        if let Err(error) = file.save(&Latest { teacher: id }) {
            tracing::warn!(%error, "who signed in can't be remembered");
        }
    }

    /// The console's key, in the hands of this teacher. The very first time it is made.
    /// One that can't be read is never replaced: every student PC would stop trusting
    /// this console.
    pub fn open(&self, id: u32, password: &str) -> Result<Identity, ProfileError> {
        match self.stored_key(id)? {
            None => {
                let identity = Identity::generate()?;
                self.key_file(id).create(identity.private_bytes())?;
                Ok(identity)
            }
            Some(StoredKey::Open(identity)) => Ok(identity),
            Some(StoredKey::Locked { public, key }) => {
                let private = key.open(password, PURPOSE).ok_or(ProfileError::WrongPassword)?;
                let identity = Identity::from_private(private)?;
                if identity.public() != public {
                    return Err(ProfileError::DamagedKey(self.folder(id).join(KEY_FILE)));
                }
                Ok(identity)
            }
        }
    }

    /// Whether this is the password, or there is none.
    pub fn is_password(&self, id: u32, password: &str) -> Result<bool, ProfileError> {
        match self.open(id, password) {
            Ok(_) => Ok(true),
            Err(ProfileError::WrongPassword) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Whoever holds the key can give it to a colleague under a new password, also to one
    /// who has forgotten the old one. Without a password, it opens for anyone at this PC.
    pub fn set_password(
        &self,
        id: u32,
        identity: &Identity,
        password: Option<&str>,
    ) -> Result<(), ProfileError> {
        match self.stored_key(id)? {
            Some(key) if key.public() == identity.public() => {
                Ok(self.key_file(id).replace(&sealed(identity, password)?)?)
            }
            _ => Err(ProfileError::OtherKey),
        }
    }

    /// Starts a folder for another teacher with these settings.
    pub fn add(
        &self,
        identity: &Identity,
        settings: &ConsoleSettings,
        password: Option<&str>,
    ) -> Result<Profile, ProfileError> {
        let bytes = sealed(identity, password)?;
        let failed = |path: &Path, source| ProfileError::Folder { path: path.into(), source };
        let others = self.others();
        fs::create_dir_all(&others).map_err(|source| failed(&others, source))?;
        let mut id = FIRST + 1;
        loop {
            let folder = self.folder(id);
            match fs::create_dir(&folder) {
                Ok(()) => break,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => id += 1,
                Err(source) => return Err(failed(&folder, source)),
            }
        }
        let written = self
            .settings_file(id)
            .save(settings)
            .map_err(ProfileError::from)
            .and_then(|()| Ok(self.key_file(id).create(&bytes)?));
        if let Err(error) = written {
            // It has been made just now, so nothing else is in it.
            let _ = fs::remove_dir_all(self.folder(id));
            return Err(error);
        }
        let name = settings.display_name.clone();
        Ok(Profile { id, name, has_password: password.is_some() })
    }

    /// Deletes a teacher's plan, settings, reports and log. The key goes first, so that
    /// nobody signs in to what is left if something can't be deleted.
    pub fn remove(&self, id: u32) -> Result<(), ProfileError> {
        if id == FIRST {
            return Err(ProfileError::IsFirst);
        }
        let folder = self.folder(id);
        let key = folder.join(KEY_FILE);
        match fs::remove_file(&key) {
            Err(source) if source.kind() != io::ErrorKind::NotFound => {
                return Err(ProfileError::Folder { path: key, source });
            }
            _ => {}
        }
        fs::remove_dir_all(&folder).map_err(|source| ProfileError::Folder { path: folder, source })
    }

    /// Takes over what colleagues with the same key have learned about the PCs since this
    /// teacher was here. Each PC tells only the console that it is connected to.
    pub fn learn(&self, id: u32, now: Timestamp) -> Result<(), ProfileError> {
        let file = self.settings_file(id);
        let written = |id| fs::metadata(self.settings_file(id).path()).and_then(|it| it.modified());
        let own_time = written(id).unwrap_or(SystemTime::UNIX_EPOCH);
        let Some(own_key) = self.stored_key(id)?.map(|key| key.public()) else { return Ok(()) };
        let mut own = file.load()?.value;
        let mut is_news = false;
        for other in [FIRST].into_iter().chain(self.other_ids()?).filter(|other| *other != id) {
            // Somebody else's damaged files are no reason to keep this teacher waiting.
            let key = self.stored_key(other).ok().flatten().map(|key| key.public());
            let Ok(theirs) = self.settings_file(other).load() else { continue };
            if key == Some(own_key) {
                let is_newer = written(other).is_ok_and(|theirs| theirs > own_time);
                is_news |= own.learn_from(&theirs.value, is_newer, now);
            }
        }
        if is_news { Ok(file.save(&own)?) } else { Ok(()) }
    }
}

/// What goes into the key file: the key as it is, or what it is for and a lock.
fn sealed(identity: &Identity, password: Option<&str>) -> Result<Zeroizing<Vec<u8>>, ProfileError> {
    let private = identity.private_bytes();
    Ok(Zeroizing::new(match password {
        None => private.to_vec(),
        Some(password) => {
            let locked = LockedKey::new(private, password, PURPOSE)?;
            [&identity.public().0[..], locked.as_bytes()].concat()
        }
    }))
}

#[cfg(test)]
mod tests {
    use rw_console::KnownPc;
    use tempfile::TempDir;

    use super::*;

    const PASSWORD: &str = "blue whale 7";

    fn first() -> (TempDir, Profiles, Identity) {
        let folder = TempDir::new().unwrap();
        let profiles = Profiles::new(folder.path());
        let identity = profiles.open(FIRST, "").unwrap();
        let settings = ConsoleSettings { display_name: "Ms Okonkwo".into(), ..Default::default() };
        profiles.settings_file(FIRST).save(&settings).unwrap();
        (folder, profiles, identity)
    }

    fn named(name: &str) -> ConsoleSettings {
        ConsoleSettings { display_name: name.into(), ..Default::default() }
    }

    fn names(profiles: &Profiles) -> Vec<(u32, String, bool)> {
        let list = profiles.list().unwrap();
        list.into_iter().map(|it| (it.id, it.name, it.has_password)).collect()
    }

    #[test]
    fn a_console_from_before_there_were_teachers_opens_as_it_was() {
        let folder = TempDir::new().unwrap();
        let old = Identity::generate().unwrap();
        SecretFile::new(folder.path().join(KEY_FILE), "console identity", Scope::User)
            .create(old.private_bytes())
            .unwrap();
        let profiles = Profiles::new(folder.path());
        assert_eq!(profiles.open(FIRST, "").unwrap().public(), old.public());
        assert_eq!(names(&profiles), [(FIRST, "Teacher".to_owned(), false)]);
        // A damaged key is never replaced by a new one.
        fs::write(folder.path().join(KEY_FILE), "damaged").unwrap();
        assert!(profiles.open(FIRST, "").is_err());
        assert_eq!(fs::read(folder.path().join(KEY_FILE)).unwrap(), b"damaged");
    }

    #[test]
    fn colleagues_share_the_key_but_not_the_password() {
        let (_folder, profiles, identity) = first();
        let lind = profiles.add(&identity, &named("Mr Lind"), Some(PASSWORD)).unwrap();
        let adler = profiles.add(&identity, &named("Dr Adler"), None).unwrap();
        assert_eq!(
            names(&profiles),
            [
                (FIRST, "Ms Okonkwo".to_owned(), false),
                (adler.id, "Dr Adler".to_owned(), false),
                (lind.id, "Mr Lind".to_owned(), true),
            ]
        );
        assert!(matches!(profiles.open(lind.id, ""), Err(ProfileError::WrongPassword)));
        assert!(matches!(profiles.open(lind.id, "blue whale 8"), Err(ProfileError::WrongPassword)));
        assert_eq!(profiles.open(lind.id, PASSWORD).unwrap().public(), identity.public());
        // Somebody who has forgotten it gets a new one from a colleague.
        profiles.set_password(lind.id, &identity, Some("green turtle 8")).unwrap();
        assert!(!profiles.is_password(lind.id, PASSWORD).unwrap());
        assert!(profiles.is_password(lind.id, "green turtle 8").unwrap());
        profiles.set_password(lind.id, &identity, None).unwrap();
        assert_eq!(profiles.open(lind.id, "").unwrap().public(), identity.public());
        // But only from one with the same key.
        let stranger = Identity::generate().unwrap();
        let refused = profiles.set_password(lind.id, &stranger, None);
        assert!(matches!(refused, Err(ProfileError::OtherKey)));
        let too_short = profiles.set_password(lind.id, &identity, Some("short"));
        assert!(matches!(too_short, Err(ProfileError::Password(KeyError::TooShort))));
        assert!(!names(&profiles)[2].2);
    }

    #[test]
    fn whoever_leaves_takes_everything_with_them() {
        let (_folder, profiles, identity) = first();
        let lind = profiles.add(&identity, &named("Mr Lind"), None).unwrap();
        fs::write(profiles.folder(lind.id).join("actions.redb"), "log").unwrap();
        profiles.remember(lind.id);
        assert_eq!(profiles.latest(), lind.id);
        profiles.remove(lind.id).unwrap();
        assert!(!profiles.folder(lind.id).exists());
        assert_eq!(names(&profiles).len(), 1);
        assert!(matches!(profiles.remove(FIRST), Err(ProfileError::IsFirst)));
        // What broke off halfway is no teacher.
        fs::create_dir_all(profiles.folder(2)).unwrap();
        assert_eq!(names(&profiles).len(), 1);
        assert_eq!(profiles.add(&identity, &named("Dr Adler"), None).unwrap().id, 3);
    }

    #[test]
    fn only_one_console_is_open_at_a_time() {
        let (_folder, profiles, _identity) = first();
        let hold = profiles.hold(Duration::ZERO).unwrap().unwrap();
        assert!(profiles.hold(Duration::from_millis(150)).unwrap().is_none());
        // Whoever signs out lets the next one in, who is waiting already.
        let others = profiles.clone();
        let next = std::thread::spawn(move || others.hold(Duration::from_secs(20)).unwrap());
        std::thread::sleep(Duration::from_millis(50));
        drop(hold);
        assert!(next.join().unwrap().is_some());
    }

    #[test]
    fn colleagues_with_the_same_key_know_the_same_pcs() {
        let (_folder, profiles, identity) = first();
        let pc = KnownPc {
            key: PublicKey([7; 32]),
            name: "LAB-07".into(),
            nickname: None,
            address: None,
            cards: Vec::new(),
            group: Vec::new(),
            place: None,
            server: None,
        };
        let lind = profiles.add(&identity, &named("Mr Lind"), Some(PASSWORD)).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let newer = ConsoleSettings { pcs: vec![pc], ..named("Mr Lind") };
        profiles.settings_file(lind.id).save(&newer).unwrap();
        let known = |id| {
            let pcs = profiles.settings_file(id).load().unwrap().value.pcs;
            pcs.into_iter().map(|pc| pc.name).collect::<Vec<_>>()
        };
        assert!(known(FIRST).is_empty());
        profiles.learn(FIRST, Timestamp::now()).unwrap();
        assert_eq!(known(FIRST), ["LAB-07"]);
        // Somebody whose console has another key looks after other PCs.
        let stranger = Identity::generate().unwrap();
        let other = profiles.add(&stranger, &named("Dr Adler"), None).unwrap();
        profiles.learn(other.id, Timestamp::now()).unwrap();
        assert!(known(other.id).is_empty());
    }
}
