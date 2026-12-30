//! The shared history with the made-up database, and with a real PostgreSQL server if this
//! PC has its programs.
//!
//! `ROOMWRIGHT_POSTGRES` says in which folder they are. The server that is started has a
//! folder of its own, listens only on this PC, and is gone afterwards.
//! `ROOMWRIGHT_POSTGRES_TLS` may name a folder with a certificate in `cert.pem` and
//! `key.pem`, and then encryption is tried as well.

use std::{
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

use rw_proto::{PageSeen, PublicKey, UsageNote, Used};

use crate::{
    DatabaseError, DatabaseSettings, PretendDatabase, Rights, Secret, SharedAction, SharedHistory,
    SharedNote, SharedPc, postgres::Database,
};

const PASSWORD: &str = "blue whale ü";
/// What whoever looks after the database reads.
const PAGE: &str = include_str!("../../../DATABASE.md");

struct Server {
    process: Child,
    port: u16,
    _folder: tempfile::TempDir,
}

fn quiet(program: PathBuf) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command
}

impl Server {
    fn start(programs: &Path, certificate: Option<&Path>) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let (data, password) = (folder.path().join("data"), folder.path().join("password"));
        fs::write(&password, PASSWORD).unwrap();
        let made = quiet(programs.join("initdb.exe"))
            .args(["-U", "admin", "-A", "scram-sha-256", "-E", "UTF8", "--locale=C", "--no-sync"])
            .arg("-D")
            .arg(&data)
            .arg("--pwfile")
            .arg(&password)
            .status();
        assert!(made.unwrap().success());
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut settings = format!("listen_addresses = '127.0.0.1'\nport = {port}\nfsync = off\n");
        if let Some(from) = certificate {
            fs::copy(from.join("cert.pem"), data.join("server.crt")).unwrap();
            fs::copy(from.join("key.pem"), data.join("server.key")).unwrap();
            settings.push_str("ssl = on\n");
        }
        fs::write(data.join("postgresql.auto.conf"), settings).unwrap();
        let ways = "host all trusting 127.0.0.1/32 trust\nhost all clear 127.0.0.1/32 password\n\
                    host all old 127.0.0.1/32 md5\nhost all all 127.0.0.1/32 scram-sha-256\n";
        fs::write(data.join("pg_hba.conf"), ways).unwrap();
        let process = quiet(programs.join("postgres.exe")).arg("-D").arg(&data).spawn().unwrap();
        let server = Self { process, port, _folder: folder };
        for _ in 0..100 {
            if server.database("admin", "postgres").is_ok() {
                return server;
            }
            thread::sleep(Duration::from_millis(100));
        }
        panic!("the server didn't start");
    }

    fn settings(&self, user: &str, database: &str) -> DatabaseSettings {
        DatabaseSettings {
            address: format!("127.0.0.1:{}", self.port),
            database: database.into(),
            user: user.into(),
            certificate: String::new(),
        }
    }

    /// Confirms whatever certificate the server has.
    fn confirmed(&self, user: &str, database: &str) -> DatabaseSettings {
        let mut settings = self.settings(user, database);
        let password = Secret::new(PASSWORD);
        if let Err(DatabaseError::UnknownCertificate { fingerprint, .. }) =
            Database::connect(&settings, &password)
        {
            settings.certificate = fingerprint;
        }
        settings
    }

    fn database(&self, user: &str, database: &str) -> Result<Database, DatabaseError> {
        Database::connect(&self.confirmed(user, database), &Secret::new(PASSWORD))
    }

    fn history(&self, user: &str) -> Result<SharedHistory, DatabaseError> {
        SharedHistory::open(&self.confirmed(user, "school"), &Secret::new(PASSWORD))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        // Its helpers notice it a moment later, and then the folder can go.
        thread::sleep(Duration::from_secs(1));
    }
}

fn notes() -> Vec<SharedNote> {
    let minute = 60_000;
    let start = 1_798_000_000_123;
    let used = [
        Used::Pc { arrived: true, active: 200_000 },
        Used::Program {
            name: "Writer \"for\" \\ {all}, NULL".into(),
            file: "writer.exe".into(),
            front: 290_000,
            active: u32::MAX,
        },
        Used::Site { site: "wikipedia.org".into(), page: None, front: 5, active: 0 },
        Used::Site {
            site: "example.org".into(),
            page: Some(PageSeen { address: "https://example.org/ü".into(), title: "".into() }),
            front: 5,
            active: 0,
        },
        Used::Process {
            name: "NULL".into(),
            file: "".into(),
            started: 3,
            processor: 12,
            memory: 9_000_000_000,
        },
    ];
    let note = |(index, used): (usize, Used)| SharedNote {
        pc: PublicKey([7; 32]),
        number: index as u64 + 1,
        note: UsageNote {
            user: "ä'mi\tra\n😀".into(),
            began: start + index as i64 * minute,
            ended: start + (index as i64 + 5) * minute + 1,
            used,
        },
    };
    used.into_iter().enumerate().map(note).collect()
}

fn pc_of(desk: &str) -> SharedPc {
    SharedPc {
        pc: PublicKey([7; 32]),
        name: "LAB-01".into(),
        desk: desk.into(),
        room: "Year 8 / Set 1".into(),
    }
}

fn actions() -> [SharedAction; 2] {
    [(1_000, None), (2_001, Some("\"no\"".to_owned()))].map(|(at, refused)| SharedAction {
        at,
        number: 1,
        teacher: "Ms Okonkwo".into(),
        target: "Amira Khan".into(),
        action: "look.lock".into(),
        detail: "".into(),
        refused,
    })
}

fn read(history: &mut SharedHistory, time: std::ops::Range<i64>) -> Vec<(PublicKey, UsageNote)> {
    let mut found = Vec::new();
    history.each_note(time, |pc, note| found.push((pc, note))).unwrap();
    found
}

/// What a real server and the made-up one have to do in the same way.
fn it_keeps_everything(history: &mut SharedHistory) {
    let all_rights = Rights { write: true, read: true, delete: true };
    assert_eq!(history.rights().unwrap(), all_rights);

    // ---- Notes
    let sent = notes();
    assert_eq!(history.add_notes(&sent).unwrap(), 5);
    assert_eq!(history.add_notes(&sent).unwrap(), 0, "the same ones change nothing");
    let all: Vec<_> = sent.iter().map(|it| (it.pc, it.note.clone())).collect();
    assert_eq!(read(history, 0..i64::MAX), all);
    let (second, last) = (sent[1].note.began, sent[4].note.began);
    // The first goes on until then, and what begins at the end doesn't count.
    assert_eq!(read(history, second..last), all[..4]);
    assert_eq!(read(history, second + 5 * 60_000 + 1..i64::MAX), all[1..]);
    assert_eq!(read(history, second..second), []);
    let many: Vec<_> = (0..2_000)
        .map(|index| SharedNote {
            pc: PublicKey([9; 32]),
            number: index,
            note: UsageNote { began: index as i64, ..sent[1].note.clone() },
        })
        .collect();
    let started = std::time::Instant::now();
    assert_eq!(history.add_notes(&many).unwrap(), 2_000);
    println!("2,000 notes in {:?}", started.elapsed());
    assert_eq!(history.forget_notes(&[PublicKey([9; 32])], 1_990).unwrap(), 1_990);
    assert_eq!(history.forget_notes(&[], i64::MAX).unwrap(), 0);
    assert_eq!(read(history, 0..i64::MAX).len(), 15);

    // ---- Names
    history.tell_pcs(&[pc_of("Amira Khan")]).unwrap();
    history.tell_pcs(&[pc_of("Ben Otieno")]).unwrap();
    assert_eq!(history.pcs().unwrap(), [pc_of("Ben Otieno")]);

    // ---- Actions
    let (one, other) = (PublicKey([1; 32]), PublicKey([2; 32]));
    let done = actions();
    assert_eq!(history.add_actions(&one, &done).unwrap(), 2);
    assert_eq!(history.add_actions(&one, &done).unwrap(), 0);
    assert_eq!(history.add_actions(&other, &done[..1]).unwrap(), 1);
    let latest = history.actions(0..i64::MAX, 2).unwrap();
    assert_eq!(latest, [done[1].clone(), done[0].clone()]);
    assert_eq!(history.actions(1_000..2_001, 9).unwrap().len(), 2);
    assert_eq!(history.forget_actions(&one, 2_001).unwrap(), 1);
    assert_eq!(history.actions(0..i64::MAX, 9).unwrap().len(), 2);
}

#[test]
fn the_made_up_database_does_the_same() {
    let password = Secret::new(PASSWORD);
    let database = PretendDatabase::start(&password);
    let wrong = SharedHistory::open(&database.settings(), &Secret::new("x"));
    assert_eq!(wrong.err().unwrap().to_string(), "the user name or the password is wrong");
    let mut history = SharedHistory::open(&database.settings(), &password).unwrap();
    it_keeps_everything(&mut history);
    assert_eq!((database.notes(), database.visits()), (15, 1));
    assert_eq!(database.desks(), ["Ben Otieno"]);
    assert_eq!(database.actions()[0], ["Ms Okonkwo", "look.lock", "Amira Khan"]);

    database.allow_only_writing();
    assert_eq!(history.rights().unwrap(), Rights { write: true, read: false, delete: false });
    let refused = history.actions(0..i64::MAX, 9).unwrap_err();
    assert!(refused.to_string().starts_with("the account isn't allowed to do that"), "{refused}");
    database.refuse("53100", "could not extend file");
    let full = history.add_notes(&notes()).unwrap_err();
    assert_eq!(full.to_string(), "the server's drive is full");
    database.accept();
    assert_eq!(history.add_notes(&notes()).unwrap(), 0);
}

#[test]
#[ignore = "needs the programs of a PostgreSQL server"]
fn a_real_server_keeps_the_history() {
    let Some(programs) = std::env::var_os("ROOMWRIGHT_POSTGRES") else { return };
    let certificate = std::env::var_os("ROOMWRIGHT_POSTGRES_TLS").map(PathBuf::from);
    let server = Server::start(Path::new(&programs), certificate.as_deref());

    // ---- Who gets in, and how
    let mut admin = server.database("admin", "postgres").unwrap();
    for question in [
        format!("CREATE ROLE school LOGIN PASSWORD '{PASSWORD}'"),
        format!("CREATE ROLE writer LOGIN PASSWORD '{PASSWORD}'"),
        format!("CREATE ROLE clear LOGIN PASSWORD '{PASSWORD}'"),
        "CREATE ROLE trusting LOGIN".into(),
        "SET password_encryption = 'md5'".into(),
        format!("CREATE ROLE old LOGIN PASSWORD '{PASSWORD}'"),
        "CREATE DATABASE school OWNER school".into(),
    ] {
        admin.run(&question).unwrap();
    }
    let mut is_encrypted = String::new();
    admin
        .ask("SELECT ssl, version FROM pg_stat_ssl WHERE pid = pg_backend_pid()", &[], |row| {
            is_encrypted = format!("{row:?}");
        })
        .unwrap();
    println!("encrypted: {is_encrypted}");
    let why = |user: &str, database: &str| server.database(user, database).err().unwrap();
    assert!(matches!(why("old", "school"), DatabaseError::OldPassword));
    assert!(matches!(why("clear", "school"), DatabaseError::OldPassword));
    assert_eq!(why("school", "nowhere").to_string(), "the server has no database with this name");
    let wrong = Database::connect(&server.confirmed("school", "school"), &Secret::new("x"));
    assert_eq!(wrong.err().unwrap().to_string(), "the user name or the password is wrong");
    assert!(server.database("trusting", "school").is_ok());

    // ---- Tables
    let no_tables = server.history("writer").err().unwrap();
    assert!(matches!(no_tables, DatabaseError::NoTables), "{no_tables}");
    thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| server.history("school").unwrap());
        }
    });
    let mut history = server.history("school").unwrap();
    it_keeps_everything(&mut history);

    // ---- An account that may only add something
    let mut owner = server.database("school", "school").unwrap();
    owner
        .run(
            "GRANT INSERT ON roomwright_usage, roomwright_actions TO writer; \
             GRANT SELECT, INSERT, UPDATE ON roomwright_pcs TO writer;",
        )
        .unwrap();
    let mut writer = server.history("writer").unwrap();
    assert_eq!(writer.rights().unwrap(), Rights { write: true, read: false, delete: false });
    assert_eq!(writer.add_notes(&notes()).unwrap(), 0);
    assert_eq!(writer.add_actions(&PublicKey([2; 32]), &actions()).unwrap(), 1);
    writer.tell_pcs(&[pc_of("Chloe Martin")]).unwrap();
    let refused = writer.each_note(0..i64::MAX, |_, _| {}).unwrap_err();
    assert!(refused.to_string().starts_with("the account isn't allowed to do that"), "{refused}");
    // After a refusal the connection can still be used.
    assert_eq!(writer.pcs().unwrap(), [pc_of("Chloe Martin")]);

    the_page_is_right(&server, &mut admin);
}

/// Does what the page for whoever looks after the database says, step by step.
fn the_page_is_right(server: &Server, admin: &mut Database) {
    let blocks: Vec<&'static str> =
        PAGE.split("```sql\n").skip(1).filter_map(|rest| rest.split("```").next()).collect();
    let (first, others) = blocks.split_first().unwrap();
    // Here, passwords were kept in the old way before. That's what the first line is for.
    // A database can't be made together with something else.
    for question in first.split_inclusive(";\n") {
        admin.run(question).unwrap();
    }
    let password_of = |block: &'static str| {
        block.split("PASSWORD '").nth(1).and_then(|rest| rest.split('\'').next()).unwrap()
    };
    let sign_in = |user: &str, password: &str| {
        SharedHistory::open(&server.confirmed(user, "roomwright"), &Secret::new(password)).unwrap()
    };
    let mut history = sign_in("roomwright", password_of(first));
    history.tell_pcs(&[pc_of("Amira Khan")]).unwrap();
    let sent = notes();
    let many: Vec<_> = (0..20_000)
        .map(|index| {
            let SharedNote { pc, note, .. } = sent[index % sent.len()].clone();
            let began = 1_800_000_000_000 + index as i64 * 60_000;
            SharedNote { pc, number: index as u64, note: UsageNote { began, ..note } }
        })
        .collect();
    for part in many.chunks(2_000) {
        history.add_notes(part).unwrap();
    }
    let mut owner = server.database("admin", "roomwright").unwrap();
    let mut size = 0;
    let question = "SELECT pg_total_relation_size('roomwright_usage')";
    owner.ask(question, &[], |row| size = row[0].unwrap().parse::<usize>().unwrap()).unwrap();
    println!("{} bytes for each note", size / many.len());

    for block in others {
        owner.run(block).unwrap_or_else(|error| panic!("{error} in {block}"));
        let Some(words) = block.strip_prefix("CREATE ROLE ") else { continue };
        let user = words.split(' ').next().unwrap();
        let mut history = sign_in(user, password_of(block));
        let is_reader = user == "reader";
        let rights = Rights { write: !is_reader, read: is_reader, delete: false };
        assert_eq!(history.rights().unwrap(), rights, "{user}");
    }
}

#[test]
fn the_page_explains_every_column() {
    let columns = crate::history::MAKE.lines().filter_map(|line| line.strip_prefix("    "));
    let names: Vec<&str> = columns.filter_map(|line| line.split(' ').next()).collect();
    assert!(names.len() > 25);
    for name in names.into_iter().filter(|name| *name != "PRIMARY") {
        assert!(PAGE.contains(&format!("`{name}`")), "{name} isn't on the page");
    }
}
