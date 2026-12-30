//! Sends files to a made-up server on this PC, in the way each kind of storage wants it.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use rw_cloud::{
    PretendServer, Secret, SendError, Storage, StorageKind, StorageSettings, open_storage,
};
use tempfile::TempDir;

const BIG: usize = (8 << 20) * 2 + 1234;

fn to(name: &str) -> Vec<String> {
    ["Roomwright", "Room 12", "2026-12-30", name].map(str::to_owned).to_vec()
}

struct Case {
    server: PretendServer,
    storage: Arc<dyn Storage>,
    folder: TempDir,
}

impl Case {
    fn new(kind: StorageKind) -> Self {
        Self::with_speed(kind, None)
    }

    fn with_speed(kind: StorageKind, fastest: Option<u32>) -> Self {
        let server = PretendServer::start();
        let secret = match kind {
            StorageKind::Azure => "sv=2024-11-04&sr=c&sp=cw&sig=ab%2Fc%3D",
            _ => "a secret / of + 12",
        };
        let address = match kind {
            StorageKind::Azure => "/films",
            StorageKind::WebDav => "/dav/",
            _ => "",
        };
        let settings = StorageSettings {
            kind: Some(kind),
            address: server.address(address),
            region: "eu-west-2".into(),
            bucket: "hill-school".into(),
            user: "léa".into(),
            folder: "Roomwright".into(),
            fastest,
            ..StorageSettings::default()
        };
        let settings = match kind {
            StorageKind::S3 => StorageSettings { user: "KEY1".into(), ..settings },
            _ => settings,
        };
        let storage = open_storage(&settings, &Secret::new(secret), Path::new("")).unwrap();
        if kind == StorageKind::S3 {
            server.check_signatures("KEY1", &Secret::new(secret), "eu-west-2");
        }
        Self { server, storage, folder: tempfile::tempdir().unwrap() }
    }

    fn write(&self, length: usize) -> (PathBuf, Vec<u8>) {
        let bytes: Vec<u8> = (0..length).map(|at| (at / 7 + at / 4096) as u8).collect();
        let path = self.folder.path().join(format!("{length}.mp4"));
        fs::write(&path, &bytes).unwrap();
        (path, bytes)
    }
}

const KINDS: [(StorageKind, &str); 3] = [
    (StorageKind::S3, "/hill-school/Roomwright/Room%2012/2026-12-30/"),
    (StorageKind::Azure, "/films/Roomwright/Room%2012/2026-12-30/"),
    (StorageKind::WebDav, "/dav/Roomwright/Room%2012/2026-12-30/"),
];

#[test]
fn files_of_any_size_arrive_whole() {
    for (kind, folder) in KINDS {
        let case = Case::new(kind);
        for length in [0, 5, BIG] {
            let (file, bytes) = case.write(length);
            let name = format!("Léa & Tom (2) {length}.mp4");
            let last = std::cell::Cell::new(0);
            let watch = |sent: u64| {
                assert!(sent >= last.get() || sent == 0, "it counts backwards");
                last.set(sent.max(last.get()));
                true
            };
            case.storage.send(&file, &to(&name), &watch).unwrap();
            let path = format!("{folder}L%C3%A9a%20%26%20Tom%20%282%29%20{length}.mp4");
            assert!(case.server.file(&path) == Some(bytes), "{kind:?}: {path}");
            assert_eq!(last.get(), length as u64, "{kind:?}");
        }
        assert_eq!(case.server.names().len(), 3);
        assert_eq!(case.server.loose_parts(), 0);
    }
}

#[test]
fn trying_out_leaves_nothing_behind() {
    for (kind, _) in KINDS {
        let case = Case::new(kind);
        case.storage.try_out(&["Roomwright".to_owned()]).unwrap();
        let heard = case.server.heard();
        assert!(heard.iter().any(|it| it.path.contains("/Roomwright/Roomwright%20test.txt")));
        assert!(case.server.names().is_empty(), "{kind:?}");
    }
}

#[test]
fn a_wrong_secret_is_told_at_once() {
    let case = Case::new(StorageKind::S3);
    case.server.check_signatures("KEY1", &Secret::new("another"), "eu-west-2");
    let error = case.storage.try_out(&[]).unwrap_err();
    assert!(matches!(error, SendError::Refused { status: 403, .. }), "{error}");
    assert!(error.to_string().ends_with("The signature does not match."), "{error}");
    assert_eq!(case.server.heard().len(), 1);
}

#[test]
fn bad_luck_passes() {
    for (kind, _) in &KINDS[..2] {
        let case = Case::new(*kind);
        let (file, bytes) = case.write(BIG);
        case.server.refuse_times(503, 1);
        case.storage.send(&file, &to("a.mp4"), &|_| true).unwrap();
        let names = case.server.names();
        assert!(case.server.file(&names[0]) == Some(bytes), "{kind:?}");
    }
}

#[test]
fn stopping_throws_the_parts_away() {
    let case = Case::new(StorageKind::S3);
    let (file, _) = case.write(BIG);
    let error = case.storage.send(&file, &to("a.mp4"), &|sent| sent < 9 << 20).unwrap_err();
    assert!(error.was_stopped(), "{error}");
    let (names, parts) = (case.server.names(), case.server.loose_parts());
    assert!(names.is_empty() && parts == 0, "{names:?} {parts}");
}

#[test]
fn others_keep_some_of_the_line() {
    let case = Case::with_speed(StorageKind::WebDav, Some(1000));
    let (file, bytes) = case.write(500_000);
    let start = Instant::now();
    case.storage.send(&file, &to("a.mp4"), &|_| true).unwrap();
    assert!(start.elapsed() > Duration::from_millis(400), "{:?}", start.elapsed());
    assert!(case.server.file(&case.server.names()[0]) == Some(bytes));
}

#[test]
fn folders_are_made_once_and_again_if_they_are_gone() {
    let case = Case::new(StorageKind::WebDav);
    let (file, _) = case.write(5);
    let made = || case.server.heard().iter().filter(|it| it.method == "MKCOL").count();
    case.storage.send(&file, &to("a.mp4"), &|_| true).unwrap();
    case.storage.send(&file, &to("b.mp4"), &|_| true).unwrap();
    assert_eq!(made(), 3);
    case.server.refuse_times(409, 1);
    case.storage.send(&file, &to("c.mp4"), &|_| true).unwrap_err();
    // It looks again, and hears that they are there.
    case.storage.send(&file, &to("c.mp4"), &|_| true).unwrap();
    assert_eq!((made(), case.server.names().len()), (6, 3));
}

#[test]
fn a_missing_file_is_only_a_problem_of_that_file() {
    for (kind, _) in KINDS {
        let case = Case::new(kind);
        let gone = case.folder.path().join("gone.mp4");
        let error = case.storage.send(&gone, &to("a.mp4"), &|_| true).unwrap_err();
        assert!(error.is_about_the_file(), "{error}");
    }
}
