//! Tries Windows' own curl with made-up FTP servers on this PC.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    sync::{Arc, Mutex},
    thread,
};

use rw_cloud::{Parcel, Problem, Secret, Storage, StorageKind, StorageSettings, open_storage};

const PASSWORD: &str = "blue \"whale\" \\7";

fn settings(address: &str) -> StorageSettings {
    StorageSettings {
        kind: Some(StorageKind::Ftps),
        address: address.into(),
        user: "school".into(),
        folder: "Room 12".into(),
        ..StorageSettings::default()
    }
}

fn open(address: &str) -> Arc<dyn Storage> {
    open_storage(&settings(address), &Secret::new(PASSWORD), Path::new("")).unwrap()
}

#[test]
fn a_server_without_encryption_never_hears_the_password() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let heard = Arc::<Mutex<Vec<String>>>::default();
    let theirs = Arc::clone(&heard);
    thread::spawn(move || {
        for mut stream in listener.incoming().map_while(Result::ok) {
            let _ = stream.write_all(b"220 Welcome\r\n");
            let reader = BufReader::new(stream.try_clone().unwrap());
            for line in reader.lines().map_while(Result::ok) {
                theirs.lock().unwrap().push(line);
                let _ = stream.write_all(b"502 That isn't possible here\r\n");
            }
        }
    });
    let error = open(&address).try_out(&["Room 12".to_owned()]).unwrap_err();
    assert_eq!(error.to_string(), "the server doesn't encrypt, so no password was sent");
    let heard = heard.lock().unwrap().join("\n");
    assert!(heard.contains("AUTH"), "{heard}");
    assert!(!heard.contains("USER") && !heard.contains("PASS"), "{heard}");
}

#[test]
fn nobody_there_is_told_as_such() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    drop(listener);
    let error = open(&address).try_out(&[]).unwrap_err();
    assert_eq!(error.to_string(), "the server can't be reached");
}

#[test]
fn what_cannot_work_is_told_before() {
    let problem = |change: &dyn Fn(&mut StorageSettings)| {
        let mut settings = settings("ftp.school.example");
        change(&mut settings);
        open_storage(&settings, &Secret::new(PASSWORD), Path::new("")).err()
    };
    assert_eq!(problem(&|_| {}), None);
    assert_eq!(problem(&|it| it.address = "ftp.school.example:2121".into()), None);
    assert_eq!(problem(&|it| it.user = "a:b".into()), Some(Problem::BadUser(':')));
    for address in ["-Kfile", "ftp.example:x", "ftp.example/x", "ftp example", ":21", "a:0"] {
        let problem = problem(&|it| it.address = address.into());
        assert!(matches!(problem, Some(Problem::BadAddress(_))), "{address}: {problem:?}");
    }
}

/// `ROOMWRIGHT_FTPS=host:port` and `ROOMWRIGHT_FTPS_PASSWORD` say which server, whose
/// certificate this PC has to trust. The account is "school".
#[test]
#[ignore = "needs a real server"]
fn a_real_server_takes_files() {
    let Ok(address) = std::env::var("ROOMWRIGHT_FTPS") else { return };
    let password = std::env::var("ROOMWRIGHT_FTPS_PASSWORD").unwrap();
    let storage = open_storage(&settings(&address), &Secret::new(password), Path::new(""));
    let storage = storage.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("LAB [1] it's 10.15.03.mp4");
    fs::write(&file, vec![7; 3_000_000]).unwrap();
    let to = ["Room 12", "2026-12-30", "Léa [1] & Tom's.mp4"].map(str::to_owned);
    for _ in 0..2 {
        println!("{:?}", storage.send(&file, &to, &|_| true).map_err(|error| error.to_string()));
    }
    let many: Vec<_> = (0..20)
        .map(|number| {
            let from = folder.path().join(format!("{number}.jpg"));
            fs::write(&from, vec![number; 2000]).unwrap();
            Parcel { from, to: vec!["Room 12".into(), "LAB 1".into(), format!("{number}.jpg")] }
        })
        .collect();
    println!("{:?}", storage.send_all(&many, &|_| true).map_err(|error| error.to_string()));
    println!("{:?}", storage.try_out(&to[..1]).map_err(|error| error.to_string()));
}
