//! Sends files with Windows' own SFTP program to a made-up server on this PC.

mod ssh_server;

use std::{
    cell::Cell,
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

use rw_cloud::{
    Parcel, Problem, Secret, SendError, ServerKey, Storage, StorageKind, StorageSettings,
    ask_for_key, open_storage,
};
use ssh_server::{Door, SshServer};
use tempfile::TempDir;

const PASSWORD: &str = "pä$$ \"word\" %x 7";

/// The optional feature may be missing on some PCs.
fn has_openssh() -> bool {
    let is_there = Path::new(r"C:\Windows\System32\OpenSSH\sftp.exe").exists();
    if !is_there {
        eprintln!("skipped, because this PC has no OpenSSH");
    }
    is_there
}

struct Case {
    server: SshServer,
    settings: StorageSettings,
    folder: TempDir,
}

impl Case {
    fn new(door: Door) -> Self {
        let server = SshServer::start(Door { user: "school@hill".into(), ..door });
        let settings = StorageSettings {
            kind: Some(StorageKind::Sftp),
            address: server.address.to_string(),
            user: "school@hill".into(),
            server_key: server.key.clone(),
            ..StorageSettings::default()
        };
        // Paths with spaces and percent signs are ordinary on Windows.
        let folder = TempDir::with_prefix("Room 12 100% ").unwrap();
        Self { server, settings, folder }
    }

    fn with_password() -> Self {
        Self::new(Door { password: Some(PASSWORD.into()), ..Door::default() })
    }

    /// The program for passwords, in a folder with a space in its name.
    fn asker(&self) -> PathBuf {
        let asker = self.folder.path().join("rw answer.exe");
        if !asker.exists() {
            fs::copy(env!("CARGO_BIN_EXE_rw-answer"), &asker).unwrap();
        }
        asker
    }

    fn open(&self, secret: &str) -> Arc<dyn Storage> {
        open_storage(&self.settings, &Secret::new(secret), &self.asker()).unwrap()
    }

    fn send(&self, secret: &str, bytes: &[u8], name: &str) -> Result<(), SendError> {
        let file = self.folder.path().join("LAB [1] it's 10.15.03.mp4");
        fs::write(&file, bytes).unwrap();
        let to = ["Room 12", "2026-12-30", name].map(str::to_owned);
        self.open(secret).send(&file, &to, &|_| true)
    }

    fn names(&self) -> Vec<String> {
        self.server.disk().files.keys().cloned().collect()
    }
}

#[test]
fn files_arrive_with_a_password() {
    if !has_openssh() {
        return;
    }
    let case = Case::with_password();
    let film: Vec<u8> = (0..700_000_u32).map(|at| (at / 5) as u8).collect();
    let name = "Léa [1] & Tom's 10.15.03.mp4";
    case.send(PASSWORD, &film, name).unwrap();
    let path = format!("/home/Room 12/2026-12-30/{name}");
    assert_eq!(case.names(), [path.as_str()]);
    assert!(case.server.disk().files[&path] == film);
    // The next one finds the folders there, and even the file.
    case.send(PASSWORD, b"shorter", name).unwrap();
    assert_eq!(case.server.disk().files[&path], b"shorter");
}

#[test]
fn many_pictures_share_one_connection() {
    if !has_openssh() {
        return;
    }
    let case = Case::with_password();
    let parcels: Vec<_> = (0..30)
        .map(|number| {
            let from = case.folder.path().join(format!("{number}.jpg"));
            fs::write(&from, vec![number; 2000]).unwrap();
            Parcel { from, to: vec!["LAB [1] 10.15.03".into(), format!("{number}.jpg")] }
        })
        .collect();
    let sent = Cell::new(0);
    let watch = |bytes| {
        sent.set(bytes);
        true
    };
    case.open(PASSWORD).send_all(&parcels, &watch).unwrap();
    assert_eq!((case.names().len(), sent.get()), (30, 60_000));
    assert_eq!(case.server.disk().tries, 1);
}

#[test]
fn trying_out_leaves_nothing_behind() {
    if !has_openssh() {
        return;
    }
    let mut case = Case::with_password();
    case.settings.folder = "/home/films".into();
    let folders = case.settings.folders().unwrap();
    case.open(PASSWORD).try_out(&folders).unwrap();
    assert!(case.names().is_empty());
    assert!(case.server.disk().folders.contains("/home/films"));
}

#[test]
fn a_wrong_password_is_tried_once() {
    if !has_openssh() {
        return;
    }
    let case = Case::with_password();
    let error = case.send("another", b"film", "a.mp4").unwrap_err();
    assert_eq!(error.to_string(), "the server doesn't accept the name, password or key");
    assert_eq!(case.server.disk().tries, 1);
}

#[test]
fn key_files_open_the_door_with_and_without_a_password() {
    if !has_openssh() {
        return;
    }
    for password in ["", "blue whale 7"] {
        let folder = TempDir::with_prefix("keys 50% ").unwrap();
        let file = folder.path().join("school key");
        let made = Command::new(r"C:\Windows\System32\OpenSSH\ssh-keygen.exe")
            .args(["-q", "-t", "ed25519", "-N", password, "-C", "", "-f"])
            .arg(&file)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        let public = fs::read_to_string(folder.path().join("school key.pub")).unwrap();
        let door = Door { key: Some(public.trim().to_owned()), ..Door::default() };
        let mut case = Case::new(door);
        case.settings.key_file = Some(file);
        case.send(password, b"film", "a.mp4").unwrap();
        assert_eq!(case.names(), ["/home/Room 12/2026-12-30/a.mp4"]);
    }
}

#[test]
fn a_server_with_another_key_gets_nothing() {
    if !has_openssh() {
        return;
    }
    let mut case = Case::with_password();
    assert_eq!(ask_for_key(&case.settings.address).unwrap().0, case.server.key);
    let another = SshServer::start(Door::default());
    case.settings.server_key.clone_from(&another.key);
    let error = case.send(PASSWORD, b"film", "a.mp4").unwrap_err();
    assert!(error.to_string().starts_with("the server shows another key"), "{error}");
    assert_eq!(case.server.disk().tries, 0, "it has shown the password");

    case.settings.server_key.clear();
    let problem = open_storage(&case.settings, &Secret::new(PASSWORD), &case.asker()).err();
    assert_eq!(problem, Some(Problem::UnknownServer));
}

#[test]
fn nobody_there_is_told_as_such() {
    if !has_openssh() {
        return;
    }
    let mut case = Case::with_password();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    case.settings.address = listener.local_addr().unwrap().to_string();
    drop(listener);
    let error = case.send(PASSWORD, b"film", "a.mp4").unwrap_err();
    assert_eq!(error.to_string(), "the server can't be reached");
    let error = ask_for_key(&case.settings.address).unwrap_err();
    assert_eq!(error.to_string(), "the server can't be reached");
}

#[test]
fn keys_are_compared_by_their_short_form() {
    // GitHub publishes both: docs.github.com/en/authentication/keeping-your-account-and-data-secure/githubs-ssh-key-fingerprints
    let key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";
    let short = "SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU";
    assert_eq!(ServerKey::read(key).unwrap().fingerprint(), short);
    for bad in ["", "ssh-ed25519", "ssh-ed25519 AAAA", "a\nb AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0"]
    {
        assert_eq!(ServerKey::read(bad), None, "{bad}");
    }
}
