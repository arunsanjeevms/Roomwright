//! A class of made-up students on this PC, for getting to know the console
//! without a classroom.
//!
//! The students are real as far as the console can tell: each has a key, an
//! enrolment and an encrypted connection. Only their screens are invented, and
//! nothing leaves this PC.

mod pc;
mod screens;
mod share;
mod texts;

use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use anyhow::Context;
use rw_console::{ConsoleHandle, Place};
use rw_link::{EnrolmentFile, Identity};
use rw_proto::{Capabilities, Role};
use rw_store::SettingsFile;
use rw_student::{Desk, DeskHandle, Node, NodeConfig, StudentAction, StudentSettings};
use tempfile::TempDir;
use tokio::runtime::Handle;

use self::{
    pc::PracticePc,
    screens::{Screens, Work},
};
use crate::ui::Program;

/// What each student is called, what they are working with, which essay or page
/// it is, and how much of it is done.
const CLASS: [(&str, Program, usize, f32); 24] = [
    ("Amira Khan", Program::Writer, 0, 0.55),
    ("Ben Otieno", Program::Writer, 1, 0.2),
    ("Chloé Martin", Program::Browser, 0, 0.0),
    ("Dev Patel", Program::Tables, 0, 0.6),
    ("Ella Novak", Program::Writer, 2, 0.75),
    ("Femi Adeyemi", Program::Browser, 2, 0.0),
    ("Grace Lin", Program::Browser, 1, 0.0),
    ("Hugo Silva", Program::Game, 0, 0.0),
    ("Imani Brooks", Program::Writer, 3, 0.4),
    ("Jonas Weber", Program::Graphs, 0, 0.75),
    ("Kira Tanaka", Program::Draw, 0, 0.9),
    ("Leo Rossi", Program::Desktop, 0, 0.0),
    ("Maya Cohen", Program::Tables, 0, 0.3),
    ("Noah Fischer", Program::Browser, 0, 0.0),
    ("Olivia Costa", Program::Code, 0, 0.7),
    ("Priya Nair", Program::Writer, 4, 0.6),
    ("Quinn Murphy", Program::Draw, 0, 0.3),
    ("Rosa Alvarez", Program::Browser, 1, 0.0),
    ("Sam Okafor", Program::Writer, 5, 0.35),
    ("Tala Haddad", Program::Graphs, 0, 0.2),
    ("Uma Berg", Program::Tables, 0, 0.85),
    ("Viktor Lund", Program::Code, 0, 0.35),
    ("Wren Doyle", Program::Writer, 0, 0.9),
    ("Zoe Papadakis", Program::Draw, 0, 0.6),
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
    /// Lets go of the desks when the class ends.
    _screens: Screens,
    /// Goes away together with the class.
    _folder: TempDir,
}

impl PracticeClass {
    /// Starts the students and gives each a seat in the console's room.
    pub async fn start(console: &ConsoleHandle) -> anyhow::Result<Self> {
        Self::start_with_haste(console, 1).await
    }

    /// Students who read and answer this many times faster than usual.
    pub async fn start_with_haste(console: &ConsoleHandle, haste: u32) -> anyhow::Result<Self> {
        let folder = TempDir::with_prefix("Roomwright students ").context("making a folder")?;
        let work = CLASS.iter().enumerate().map(|(index, (_, program, number, done))| Work {
            program: *program,
            number: *number,
            done: *done,
            idle: index == IDLE,
        });
        let screens = Screens::start(work.collect(), haste)?;
        // One file enrols them all.
        let enrolment = console.create_enrolment(Role::Teacher, 1, vec![])?;
        // Each waits for the disk many times, so they do it at the same time.
        let coming = (0..CLASS.len()).map(|index| {
            let desk = Desk::start(Arc::new(PracticePc::new(&screens, index)));
            screens.meet(index, desk.clone());
            let own_folder = folder.path().join(format!("{:02}", index + 1));
            let (console, file) = (console.clone(), enrolment.clone());
            let here = Handle::current();
            tokio::task::spawn_blocking(move || {
                let node =
                    here.block_on(student(&console, desk.clone(), index, own_folder, file))?;
                anyhow::Ok((node, desk))
            })
        });
        let mut students = Vec::new();
        let mut desks = Vec::new();
        for student in coming.collect::<Vec<_>>() {
            let (node, desk) = student.await??;
            students.push(node);
            desks.push(desk);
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
        Ok(Self { students, events, _screens: screens, _folder: folder })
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

/// Switches a made-up student PC on and connects it.
async fn student(
    console: &ConsoleHandle,
    desk: DeskHandle,
    index: usize,
    folder: PathBuf,
    file: EnrolmentFile,
) -> anyhow::Result<Node> {
    std::fs::create_dir_all(&folder)?;
    SettingsFile::new(folder.join("student.toml"))
        .save(&StudentSettings { consoles: vec![file.into()], ..StudentSettings::default() })?;
    let config = NodeConfig {
        name: format!("LAB-{:02}", index + 1),
        folder,
        // Only this PC can reach it.
        listen: Some(SocketAddr::from(([127, 0, 0, 1], 0))),
        media: Capabilities::default(),
        dry_run: true,
    };
    let node = Node::start(config, Identity::generate()?, desk)
        .await
        .context("starting a made-up student")?;
    let address = node.address().to_string();
    console.add_by_address(address).await.context("connecting a made-up student")?;
    Ok(node)
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, time::Instant};

    use rw_console::{Console, ConsoleConfig, ConsoleEvent, Seat, ShareLook, ShareSource};
    use rw_media::{Frame, TestPattern, compare::difference};
    use rw_proto::{Letter, LetterKind, MessageId, MonitorChoice, PublicKey};
    use tokio::{sync::mpsc::UnboundedReceiver, time::timeout};

    use super::{share::LARGEST, *};

    const PATIENCE: Duration = Duration::from_secs(20);

    struct Lesson {
        _folder: TempDir,
        console: Console,
        events: UnboundedReceiver<ConsoleEvent>,
        class: PracticeClass,
    }

    async fn lesson(haste: u32) -> Lesson {
        let folder = TempDir::new().unwrap();
        let config = ConsoleConfig { folder: folder.path().into(), listen: None };
        let identity = Identity::generate().unwrap();
        let (console, events) =
            Console::start(config, identity, Arc::new(|_, _, _| ())).await.unwrap();
        let class = PracticeClass::start_with_haste(&console.handle(), haste).await.unwrap();
        Lesson { _folder: folder, console, events, class }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_class_takes_its_seats_and_leaves_nothing_behind() {
        let Lesson { _folder, console, events: _events, class } = lesson(1).await;
        let handle = console.handle();
        let students = class._folder.path().to_owned();

        let settings = handle.settings();
        assert_eq!(settings.pcs.len(), CLASS.len());
        for (name, ..) in CLASS {
            let pc = settings.pcs.iter().find(|pc| pc.label() == name).unwrap();
            assert!(pc.place.is_some() && pc.group.len() == 2, "{name}");
            assert!(pc.address.as_ref().unwrap().starts_with("127.0.0.1:"), "{name}");
        }
        let end = Instant::now() + PATIENCE;
        while !settings.pcs.iter().all(|pc| handle.is_online(&pc.key)) {
            assert!(Instant::now() < end, "not everyone connected");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        class.stop().await;
        drop(handle);
        console.stop().await;
        assert!(!students.exists());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn everyone_answers_but_the_one_who_is_away() {
        let mut lesson = lesson(20).await;
        let handle = lesson.console.handle();
        let choices = vec!["Yes".into(), "No".into()];
        let kind = LetterKind::Question { choices, several: false, own_words: true };
        let question = Letter { id: MessageId(3), text: "Are you ready?".into(), kind };
        let mut missing: HashSet<PublicKey> = HashSet::new();
        for pc in handle.settings().pcs {
            handle.send_letter(&pc.key, question.clone()).await.unwrap();
            if pc.label() != CLASS[IDLE].0 {
                missing.insert(pc.key);
            }
        }
        while !missing.is_empty() {
            match timeout(PATIENCE, lesson.events.recv()).await.expect("they answer in time") {
                Some(ConsoleEvent::Answered { pc, answer, .. }) => {
                    assert!(question.accepts(&answer), "{answer:?}");
                    assert!(missing.remove(&pc), "nobody answers twice, or without being there");
                }
                Some(_) => {}
                None => panic!("the console has gone"),
            }
        }
        lesson.class.stop().await;
        drop(handle);
        lesson.console.stop().await;
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn everyone_sees_a_shared_screen_and_a_few_close_it() {
        let lesson = lesson(20).await;
        let handle = lesson.console.handle();
        let pcs = handle.settings().pcs;
        let keys: Vec<PublicKey> = pcs.iter().map(|pc| pc.key).collect();
        let pattern = || TestPattern::new(9, LARGEST.0, LARGEST.1).paused();
        let there = pattern().frame_at(0);
        // It fills the made-up monitor below the bar with the buttons.
        let sees = |seat| {
            let mut picture = lesson.class._screens.picture(seat).unwrap();
            let bar = (picture.height - LARGEST.1) as usize * picture.width as usize * 4;
            let below = picture.pixels.split_off(bar);
            let below = Frame { width: LARGEST.0, height: LARGEST.1, pixels: below };
            difference(&below, &there).unwrap().worst_block < 25.0
        };
        let source = ShareSource::Own {
            open: Arc::new(move || Ok(Box::new(pattern()))),
            monitor: MonitorChoice::Primary,
        };
        assert!(!sees(0));
        let look = ShareLook { can_close: true, ..ShareLook::default() };
        handle.share(source, &keys, look).unwrap();

        let seats = |wanted| {
            let seats = handle.sharing().unwrap().seats;
            seats.values().filter(|seat| **seat == wanted).count()
        };
        let end = Instant::now() + PATIENCE;
        while seats(Seat::Closed) != 3 || seats(Seat::Watching) != CLASS.len() - 3 {
            let seats = handle.sharing().map(|sharing| sharing.seats);
            assert!(Instant::now() < end, "{seats:?}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // Whoever has closed it is back at work, and nobody else.
        let has_seat = |seat: usize| {
            let key = pcs.iter().find(|pc| pc.label() == CLASS[seat].0).unwrap().key;
            handle.sharing().unwrap().seats[&key]
        };
        while !(0..CLASS.len()).all(|seat| sees(seat) == (has_seat(seat) == Seat::Watching)) {
            assert!(Instant::now() < end, "not everyone sees it");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        handle.stop_sharing();
        while (0..CLASS.len()).any(sees) {
            assert!(Instant::now() < end, "it is still there");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        lesson.class.stop().await;
        drop(handle);
        lesson.console.stop().await;
    }
}
