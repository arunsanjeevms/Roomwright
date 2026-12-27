//! A class of made-up students on this PC, for getting to know the console
//! without a classroom.
//!
//! The students are real as far as the console can tell: each has a key, an
//! enrolment and an encrypted connection. Only their screens are invented, and
//! nothing leaves this PC.

use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use anyhow::Context;
use rw_console::{ConsoleHandle, Place};
use rw_link::Identity;
use rw_proto::{Capabilities, Role};
use rw_store::SettingsFile;
use rw_student::{Desk, DeskHandle, Node, NodeConfig, SimulatedPc, StudentAction, StudentSettings};
use tempfile::TempDir;

/// What each student is called and what they are working with.
const CLASS: [(&str, &str); 24] = [
    ("Amira Khan", "Writer"),
    ("Ben Otieno", "Writer"),
    ("Chloé Martin", "Browser"),
    ("Dev Patel", "Tables"),
    ("Ella Novak", "Writer"),
    ("Femi Adeyemi", "Browser"),
    ("Grace Lin", "Browser"),
    ("Hugo Silva", "Star Hopper"),
    ("Imani Brooks", "Writer"),
    ("Jonas Weber", "Graphs"),
    ("Kira Tanaka", "Draw"),
    ("Leo Rossi", "Writer"),
    ("Maya Cohen", "Tables"),
    ("Noah Fischer", "Browser"),
    ("Olivia Costa", "Code"),
    ("Priya Nair", "Writer"),
    ("Quinn Murphy", "Draw"),
    ("Rosa Alvarez", "Browser"),
    ("Sam Okafor", "Writer"),
    ("Tala Haddad", "Graphs"),
    ("Uma Berg", "Tables"),
    ("Viktor Lund", "Code"),
    ("Wren Doyle", "Writer"),
    ("Zoe Papadakis", "Draw"),
];
const COLUMNS: usize = 6;
/// Who does something by themselves, by their place in the list.
const IDLE: usize = 11;
const CURIOUS: usize = 15;
const UNPLUGGED: usize = 5;

const HAND_UP_AFTER: Duration = Duration::from_secs(12);
const UNPLUGGED_AFTER: Duration = Duration::from_secs(25);

pub struct PracticeClass {
    students: Vec<Node>,
    events: tokio::task::JoinHandle<()>,
    /// Goes away together with the class.
    _folder: TempDir,
}

impl PracticeClass {
    /// Starts the students and gives each a seat in the console's room.
    pub async fn start(console: &ConsoleHandle) -> anyhow::Result<Self> {
        let folder = TempDir::with_prefix("Roomwright students ").context("making a folder")?;
        let mut students = Vec::new();
        let mut desks = Vec::new();
        for (index, (_, app)) in CLASS.into_iter().enumerate() {
            let own_folder = folder.path().join(format!("{:02}", index + 1));
            let (node, desk) = student(console, index, app, own_folder).await?;
            students.push(node);
            desks.push(desk);
        }

        let joining = students.iter().map(|student| {
            let (console, address) = (console.clone(), student.address().to_string());
            tokio::spawn(async move { console.add_by_address(address).await })
        });
        // They all start at once and are only waited for in turn.
        for joined in joining.collect::<Vec<_>>() {
            joined.await?.context("connecting a made-up student")?;
        }
        console.change_settings(|settings| {
            for (index, student) in students.iter().enumerate() {
                let key = student.public_key();
                if let Some(pc) = settings.pcs.iter_mut().find(|pc| pc.key == key) {
                    pc.nickname = Some(CLASS[index].0.into());
                    pc.group = vec!["Year 8".into(), format!("Set {}", index % 2 + 1)];
                    pc.place = Some(seat(index));
                }
            }
        })?;

        let unplugged = students.remove(UNPLUGGED);
        let curious = desks.swap_remove(CURIOUS);
        let events = tokio::spawn(async move {
            tokio::time::sleep(HAND_UP_AFTER).await;
            curious.student(StudentAction::RaiseHand(true));
            tokio::time::sleep(UNPLUGGED_AFTER - HAND_UP_AFTER).await;
            unplugged.stop().await;
        });
        Ok(Self { students, events, _folder: folder })
    }

    pub async fn stop(self) {
        self.events.abort();
        let stopping = self.students.into_iter().map(|student| tokio::spawn(student.stop()));
        for stopped in stopping.collect::<Vec<_>>() {
            let _ = stopped.await;
        }
    }
}

/// Pairs of desks with aisles between them.
fn seat(index: usize) -> Place {
    let column = index % COLUMNS;
    Place { x: column as f32 + (column / 2) as f32 * 0.35, y: (index / COLUMNS) as f32 }
}

async fn student(
    console: &ConsoleHandle,
    index: usize,
    app: &str,
    folder: PathBuf,
) -> anyhow::Result<(Node, DeskHandle)> {
    std::fs::create_dir_all(&folder)?;
    let file = console.create_enrolment(Role::Teacher, 1, vec![])?;
    SettingsFile::new(folder.join("student.toml"))
        .save(&StudentSettings { consoles: vec![file.into()], ..StudentSettings::default() })?;
    let pc = Arc::new(SimulatedPc::new(index as u32 + 1));
    pc.change_status(|status| {
        status.active_app = Some(app.into());
        if index == IDLE {
            status.idle_seconds = 6 * 60;
        }
    });
    let config = NodeConfig {
        name: format!("LAB-{:02}", index + 1),
        folder,
        // Only this PC can reach it.
        listen: Some(SocketAddr::from(([127, 0, 0, 1], 0))),
        media: Capabilities::default(),
        dry_run: true,
    };
    let desk = Desk::start(pc);
    let node = Node::start(config, Identity::generate()?, desk.clone())
        .await
        .context("starting a made-up student")?;
    Ok((node, desk))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use rw_console::{Console, ConsoleConfig};

    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_class_takes_its_seats_and_leaves_nothing_behind() {
        let folder = TempDir::new().unwrap();
        let config = ConsoleConfig { folder: folder.path().into(), listen: None };
        let identity = Identity::generate().unwrap();
        let (console, _events) =
            Console::start(config, identity, Arc::new(|_, _| ())).await.unwrap();
        let handle = console.handle();
        let class = PracticeClass::start(&handle).await.unwrap();
        let students = class._folder.path().to_owned();

        let settings = handle.settings();
        assert_eq!(settings.pcs.len(), CLASS.len());
        for (name, _) in CLASS {
            let pc = settings.pcs.iter().find(|pc| pc.label() == name).unwrap();
            assert!(pc.place.is_some() && pc.group.len() == 2, "{name}");
            assert!(pc.address.as_ref().unwrap().starts_with("127.0.0.1:"), "{name}");
        }
        let end = Instant::now() + Duration::from_secs(10);
        while !settings.pcs.iter().all(|pc| handle.is_online(&pc.key)) {
            assert!(Instant::now() < end, "not everyone connected");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        class.stop().await;
        console.stop().await;
        assert!(!students.exists());
    }
}
