//! A class of made-up students on this PC, for getting to know the console
//! without a classroom.
//!
//! The students are real as far as the console can tell: each has a key, an
//! enrolment and an encrypted connection. Only their screens are invented, and
//! nothing leaves this PC.

mod files;
mod history;
mod pc;
mod power;
mod programs;
mod screens;
mod share;
mod texts;
mod voice;

use std::{net::SocketAddr, sync::Arc, time::Duration};

use anyhow::Context;
use jiff::{Timestamp, tz::TimeZone};
use rw_console::{AddError, ConsoleHandle, Place, RulesSettings};
use rw_link::Identity;
use rw_policy::{
    apps::{AppPattern, ListMode},
    ruleset::RuleSet,
    sites::{OnBlock, SitePattern, SitePolicy},
};
use rw_proto::{LastUser, PowerAction, Role};
use rw_store::SettingsFile;
use rw_student::{
    Desk, Machine, PracticeFolder, StudentAction, StudentSettings, leave_list, leave_notes,
};
use tokio::{
    runtime::Handle,
    sync::{Notify, watch},
    task::JoinHandle,
};

use self::{
    history::{NOTED, Pupil},
    pc::PracticePc,
    power::MadeUpPc,
    programs::PAGES,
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
const TRIES: u32 = 4;
/// In milliseconds.
const DAY: i64 = 24 * 60 * 60 * 1000;
/// Who does something by themselves, by their place in the list.
const IDLE: usize = 11;
const CURIOUS: usize = 15;
const UNPLUGGED: usize = 5;

const HAND_UP_AFTER: Duration = Duration::from_secs(12);
const UNPLUGGED_AFTER: Duration = Duration::from_secs(25);

pub struct PracticeClass {
    /// Each lives on its own, also while its power is off.
    pcs: Vec<JoinHandle<()>>,
    over: watch::Sender<bool>,
    events: JoinHandle<()>,
    /// Lets go of the desks when the class ends.
    screens: Screens,
    /// Goes away together with the class.
    _folder: PracticeFolder,
}

impl PracticeClass {
    /// Starts the students and gives each a seat in the console's room.
    pub async fn start(console: &ConsoleHandle) -> anyhow::Result<Self> {
        Self::begin(console, 1, None).await
    }

    /// Whatever somebody does by themselves happens on this cue, not after some seconds.
    pub async fn start_on_cue(console: &ConsoleHandle, cue: Arc<Notify>) -> anyhow::Result<Self> {
        Self::begin(console, 1, Some(cue)).await
    }

    /// Students who read and answer this many times faster than usual.
    pub async fn start_with_haste(console: &ConsoleHandle, haste: u32) -> anyhow::Result<Self> {
        Self::begin(console, haste.max(1), None).await
    }

    async fn begin(
        console: &ConsoleHandle,
        haste: u32,
        cue: Option<Arc<Notify>>,
    ) -> anyhow::Result<Self> {
        let folder = PracticeFolder::new();
        let work = CLASS.iter().enumerate().map(|(index, (name, program, number, done))| Work {
            name,
            program: *program,
            number: *number,
            done: *done,
            idle: index == IDLE,
        });
        let screens = Screens::start(work.collect(), haste)?;
        // One file enrols them all. Only administrators may delete files.
        let mut enrolment = console.create_enrolment(Role::Admin, 1, vec![])?;
        // Nobody real is behind these pages, so that everything can be tried out.
        enrolment.may_note_pages = true;
        enrolment.may_ask_for_camera = true;
        let teacher = enrolment.console_name.clone();
        let today = Timestamp::now().to_zoned_datetime(TimeZone::system()).date();
        // The PCs were switched off then.
        let yesterday = today
            .yesterday()
            .ok()
            .and_then(|day| day.at(15, 42, 0, 0).to_zoned_datetime(TimeZone::system()).ok());
        let yesterday = yesterday.context("yesterday")?.timestamp().as_millisecond();
        // Each waits for the disk many times, so they do it at the same time.
        let coming = (0..CLASS.len()).map(|index| {
            let (machine, wishes) = PracticePc::new(&screens, index);
            let machine = Arc::new(machine);
            let desk = Desk::start(machine.clone());
            screens.meet(index, desk.clone());
            let own_folder = folder.path().join(format!("{:02}", index + 1));
            let (console, file) = (console.clone(), enrolment.clone());
            let teacher = teacher.clone();
            let usual = CLASS[index].1;
            let pupil = Pupil { seat: index, name: CLASS[index].0, usual, is_idle: index == IDLE };
            let here = Handle::current();
            tokio::task::spawn_blocking(move || {
                std::fs::create_dir_all(&own_folder)?;
                SettingsFile::new(own_folder.join("student.toml")).save(&StudentSettings {
                    consoles: vec![file.into()],
                    ..StudentSettings::default()
                })?;
                let notes = pupil.notes_until(today, &TimeZone::system());
                leave_notes(&own_folder, &teacher, NOTED, &notes)?;
                let last_user = LastUser { name: account(CLASS[index].0), until: yesterday };
                let since = yesterday - 80 * DAY;
                leave_list(&own_folder, since, pc::parts(index), last_user)?;
                let mut pc = MadeUpPc {
                    name: PracticePc::name(index),
                    folder: own_folder,
                    address: SocketAddr::from(([127, 0, 0, 1], 0)),
                    identity: Identity::generate()?,
                    desk,
                    machine,
                    haste,
                };
                let node = here.block_on(async {
                    let node = pc.switch_on().await?;
                    connect(&console, node.address()).await.context("connecting a student")?;
                    anyhow::Ok(node)
                })?;
                anyhow::Ok((pc, node, wishes))
            })
        });
        let mut class = Vec::new();
        for student in coming.collect::<Vec<_>>() {
            class.push(student.await??);
        }
        console.change_settings(|settings| {
            for (index, (_, node, _)) in class.iter().enumerate() {
                let key = node.public_key();
                if let Some(pc) = settings.pcs.iter_mut().find(|pc| pc.key == key) {
                    pc.nickname = Some(CLASS[index].0.into());
                    pc.group = vec!["Year 8".into(), format!("Set {}", index % 2 + 1)];
                    pc.place = Some(seat(index));
                }
            }
            suit_the_class(&mut settings.rules);
            settings.reports.notes = Some(NOTED);
        })?;

        let curious = class[CURIOUS].0.desk.clone();
        let unplugged = Arc::clone(&class[UNPLUGGED].0.machine);
        let (over, is_over) = watch::channel(false);
        let pcs = class
            .into_iter()
            .map(|(pc, node, wishes)| tokio::spawn(pc.live(node, wishes, is_over.clone())))
            .collect();
        let events = tokio::spawn(async move {
            match &cue {
                Some(cue) => cue.notified().await,
                None => tokio::time::sleep(HAND_UP_AFTER).await,
            }
            curious.student(StudentAction::RaiseHand(true));
            if cue.is_none() {
                tokio::time::sleep(UNPLUGGED_AFTER - HAND_UP_AFTER).await;
            }
            // Someone tripped over the cable. The PC can be woken again.
            let _ = unplugged.power(PowerAction::ShutDown, true);
        });
        Ok(Self { pcs, over, events, screens, _folder: folder })
    }

    pub async fn stop(self) {
        self.events.abort();
        let _ = self.over.send(true);
        for pc in self.pcs {
            let _ = pc.await;
        }
        // Their files go with them. Someone may still be busy with one.
        let files: Vec<_> = self.screens.files.iter().map(Arc::downgrade).collect();
        drop(self.screens);
        for _ in 0..200 {
            if files.iter().all(|files| files.strong_count() == 0) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

/// The name under which somebody signs in to Windows, such as "chloe.martin".
fn account(name: &str) -> String {
    name.to_lowercase().replace('é', "e").replace(' ', ".")
}

/// Rules that say something about the programs and websites that this class has.
fn suit_the_class(rules: &mut RulesSettings) {
    for set in &mut rules.sets {
        if set.apps.mode == ListMode::BlockListed {
            set.apps.patterns.extend(AppPattern::parse("starhopper.exe").ok());
        }
    }
    let atlas = PAGES[0].0;
    let sites = ["atlas.example", "museum.example/water"];
    rules.sets.push(RuleSet {
        id: rules.new_id(),
        name: "Rivers project".into(),
        sites: SitePolicy {
            mode: ListMode::OnlyListed,
            patterns: sites.iter().filter_map(|site| SitePattern::parse(site).ok()).collect(),
            on_block: OnBlock::Redirect(format!("https://{atlas}")),
            ..SitePolicy::default()
        },
        ..RuleSet::default()
    });
}

/// Pairs of desks with aisles between them.
fn seat(index: usize) -> Place {
    let column = index % COLUMNS;
    Place { x: column as f32 + (column / 2) as f32 * 0.35, y: (index / COLUMNS) as f32 }
}

/// Everybody comes at once, which a slow or busy PC may take too long for. Whoever
/// is late gets another try.
async fn connect(console: &ConsoleHandle, address: SocketAddr) -> Result<(), AddError> {
    for _ in 1..TRIES {
        match console.add_by_address(address.to_string()).await {
            Err(error @ (AddError::Unreachable(_) | AddError::HungUp)) => {
                tracing::warn!(%error, "a made-up student couldn't connect");
            }
            result => return result,
        }
    }
    console.add_by_address(address.to_string()).await
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{HashMap, HashSet},
        sync::atomic::{AtomicU8, Ordering},
        time::Instant,
    };

    use rw_console::{
        CallEnd, CallStage, CameraEnd, CameraStage, CameraState, CollectedNote, Console,
        ConsoleConfig, ConsoleEvent, Delivery, Hears, RulesOrder, Seat, ShareLook, ShareSource,
        Sound,
    };
    use rw_media::{
        Frame, TestPattern,
        compare::difference,
        voice::{Listener, Tone, level},
    };
    use rw_proto::{
        Blocked, Command, Letter, LetterKind, MessageId, MonitorChoice, Power, PublicKey, Reply,
        RunCommand, Used,
    };
    use tempfile::TempDir;
    use tokio::{sync::mpsc::UnboundedReceiver, time::timeout};

    use super::{
        screens::{SILENT, lock},
        share::LARGEST,
        *,
    };

    /// Everyone here draws, reads and writes at the same time, and so do other tests.
    const PATIENCE: Duration = Duration::from_secs(60);

    struct Lesson {
        _folder: TempDir,
        console: Console,
        events: UnboundedReceiver<ConsoleEvent>,
        class: PracticeClass,
    }

    async fn lesson(haste: u32) -> Lesson {
        lesson_with(haste, Sound::none()).await
    }

    async fn lesson_with(haste: u32, sound: Sound) -> Lesson {
        let folder = TempDir::new().unwrap();
        let config = ConsoleConfig { sound, ..ConsoleConfig::new(folder.path().into()) };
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
    async fn there_is_something_to_report_from_the_beginning() {
        let lesson = lesson(20).await;
        let handle = lesson.console.handle();
        let end = Instant::now() + PATIENCE;
        let mut visits = HashMap::new();
        while visits.len() < CLASS.len() {
            assert!(Instant::now() < end, "only {} have told something", visits.len());
            tokio::time::sleep(Duration::from_millis(20)).await;
            visits.clear();
            let count = |collected: CollectedNote| {
                if matches!(collected.note.used, Used::Pc { arrived: true, .. }) {
                    *visits.entry(collected.note.user).or_insert(0) += 1;
                }
            };
            handle.read_usage(0..i64::MAX, count).unwrap();
        }
        assert!(visits.contains_key("chloe.martin"), "{visits:?}");
        assert!(visits.values().all(|visits| (6..=11).contains(visits)), "{visits:?}");
        // The PCs noted that long before this console asked, and it agrees.
        let settings = handle.settings();
        assert_eq!(settings.reports.notes, Some(NOTED));
        assert_eq!(settings.reports.waiting, []);
        for pc in &settings.pcs {
            assert_eq!(handle.usage_state(&pc.key).unwrap().settings, NOTED, "{}", pc.label());
        }
        lesson.class.stop().await;
        drop(handle);
        lesson.console.stop().await;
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
    async fn a_pc_goes_off_wakes_up_and_restarts() {
        let lesson = lesson(20).await;
        let handle = lesson.console.handle();
        let key = |name: &str| {
            handle.settings().pcs.iter().find(|pc| pc.label() == name).map(|pc| pc.key).unwrap()
        };
        let (one, other) = (key(CLASS[1].0), key(CLASS[2].0));
        let until = async |pc: PublicKey, online: bool, when: &str| {
            let end = Instant::now() + PATIENCE;
            while handle.is_online(&pc) != online {
                assert!(Instant::now() < end, "it should be online {when}: {online}");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let ask = async |pc: PublicKey, action, seconds| {
            let power = Power { action, seconds, force: false };
            handle.request(&pc, Command::Run(RunCommand::Power(power))).await.unwrap();
        };
        until(one, true, "at first").await;
        until(other, true, "at first").await;

        ask(one, PowerAction::ShutDown, 1).await;
        until(one, false, "when it's off").await;
        // It would have been back long ago if nobody had to wake it.
        tokio::time::sleep(Duration::from_millis(900)).await;
        assert!(!handle.is_online(&one));
        assert_eq!(handle.wake(&[one], &[]).await, []);
        until(one, true, "once it's awake").await;
        let answer = handle.request(&one, Command::Run(RunCommand::Programs)).await.unwrap();
        assert!(matches!(answer, Reply::Programs(programs) if !programs.is_empty()));

        ask(other, PowerAction::Restart, 0).await;
        until(other, false, "while it restarts").await;
        until(other, true, "after that").await;

        // The class can end while some are off.
        ask(one, PowerAction::Sleep, 0).await;
        until(one, false, "while it sleeps").await;
        lesson.class.stop().await;
        drop(handle);
        lesson.console.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_class_hears_the_teacher_and_talks_back() {
        let loudest = Arc::new(AtomicU8::new(0));
        let note = Arc::clone(&loudest);
        let sound = Sound {
            microphone: Arc::new(|| Ok(Box::new(Tone::new(200)))),
            speaker: Arc::new(move || {
                let note = Arc::clone(&note);
                let hear = move |moment: &_| {
                    note.fetch_max(level(moment), Ordering::Relaxed);
                };
                Ok(Box::new(Listener::new(|| 50, hear)))
            }),
        };
        let mut lesson = lesson_with(20, sound).await;
        let handle = lesson.console.handle();
        let settings = handle.settings();
        let key = |seat: usize| {
            settings.pcs.iter().find(|pc| pc.label() == CLASS[seat].0).map(|pc| pc.key).unwrap()
        };
        let until = async |what: &str, check: &dyn Fn() -> bool| {
            let end = Instant::now() + PATIENCE;
            while !check() {
                assert!(Instant::now() < end, "it never happened that {what}");
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };

        // One of them goes home soon.
        let class: Vec<_> = (0..CLASS.len()).filter(|seat| *seat != UNPLUGGED).map(key).collect();
        handle.speak_to(&class).unwrap();
        until("everyone tells how loud it is", &|| {
            let listeners = handle.voice().map(|voice| voice.listeners).unwrap_or_default();
            listeners.iter().all(|(pc, hears)| match hears {
                Hears::At(volume) => (*volume == 0) == (*pc == key(SILENT)),
                _ => false,
            })
        })
        .await;

        // Whoever plays doesn't want to talk.
        let (player, reader) = (key(7), key(2));
        handle.call(&player);
        let why = async {
            loop {
                let event = lesson.events.recv().await.expect("the console goes on");
                if let ConsoleEvent::CallEnded { pc, why } = event {
                    break (pc, why);
                }
            }
        };
        assert_eq!(timeout(PATIENCE, why).await.unwrap(), (player, CallEnd::Declined));

        assert_eq!(loudest.load(Ordering::Relaxed), 0, "nobody has been heard so far");
        handle.call(&reader);
        until("somebody talks", &|| {
            let call = handle.voice().and_then(|voice| voice.call);
            call.is_some_and(|call| matches!(call.stage, CallStage::Talking { .. }))
        })
        .await;
        until("they are heard", &|| loudest.load(Ordering::Relaxed) > 30).await;
        handle.stop_speaking();
        lesson.class.stop().await;
        drop(handle);
        lesson.console.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn most_switch_their_camera_on_when_asked() {
        let mut lesson = lesson(20).await;
        let handle = lesson.console.handle();
        let settings = handle.settings();
        let key = |seat: usize| {
            settings.pcs.iter().find(|pc| pc.label() == CLASS[seat].0).map(|pc| pc.key).unwrap()
        };
        // One of them goes home soon.
        let class: Vec<_> = (0..CLASS.len()).filter(|seat| *seat != UNPLUGGED).map(key).collect();
        while !class.iter().all(|pc| handle.is_online(pc)) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        handle.ask_for_cameras(&class);
        let mut ended = HashMap::new();
        let (player, busy) = (7, 9);
        let is_undecided = |(pc, camera): (PublicKey, CameraState)| {
            (camera.stage == CameraStage::Asked && pc != key(IDLE))
                || (camera.trouble.is_none() && pc == key(busy))
        };
        while ended.len() < 2 || handle.cameras().into_iter().any(is_undecided) {
            let event = timeout(PATIENCE, lesson.events.recv()).await.expect("they answer");
            if let Some(ConsoleEvent::CameraEnded { pc, why }) = event {
                ended.insert(pc, why);
            }
        }
        let refused = CameraEnd::Refused("this PC has no camera".into());
        let expected = [(key(player), CameraEnd::Declined), (key(SILENT), refused)];
        assert_eq!(ended, HashMap::from(expected));
        assert_eq!(handle.cameras().len(), class.len() - 2);
        assert_eq!(handle.cameras()[&key(IDLE)].stage, CameraStage::Asked);
        assert_eq!(handle.cameras().values().filter(|camera| camera.trouble.is_some()).count(), 1);
        lesson.class.stop().await;
        drop(handle);
        lesson.console.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn rules_make_the_class_do_something_else() {
        let mut lesson = lesson(20).await;
        let handle = lesson.console.handle();
        let settings = handle.settings();
        let key = |seat: usize| {
            settings.pcs.iter().find(|pc| pc.label() == CLASS[seat].0).map(|pc| pc.key).unwrap()
        };
        let set = |name: &str| settings.rules.sets.iter().find(|set| set.name == name).unwrap().id;
        let order = async |seat: usize, order: RulesOrder| {
            let delivery = handle.order_rules(&key(seat), order).await;
            assert_eq!(delivery.unwrap(), Delivery::Done);
        };
        let follow = |name: &str| RulesOrder::Use { set: set(name), until: None };
        let status = |seat: usize| lock(&lesson.class.screens.facts[seat].status).clone();
        let until = async |seat: usize, program: &str| {
            let end = Instant::now() + PATIENCE;
            while status(seat).active_app.as_deref() != Some(program) {
                assert!(Instant::now() < end, "{} never uses {program}", CLASS[seat].0);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let (player, reader, other_reader) = (7, 2, 5);
        for seat in [player, reader, other_reader] {
            while !handle.is_online(&key(seat)) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }

        // They close the game, try it once more, and then go on without it.
        order(player, follow("No games")).await;
        let blocked = async {
            loop {
                let event = lesson.events.recv().await.expect("the console goes on");
                if let ConsoleEvent::Blocked { pc, what } = event {
                    break (pc, what);
                }
            }
        };
        let blocked = timeout(PATIENCE, blocked).await.expect("the teacher hears of it");
        assert_eq!(blocked, (key(player), Blocked::Program("Star Hopper".into())));
        until(player, "Writer").await;
        order(player, RulesOrder::TakeAway).await;
        until(player, "Star Hopper").await;

        // Without the internet there is nothing to read.
        order(reader, follow("Exam")).await;
        until(reader, "Writer").await;
        order(reader, RulesOrder::TakeAway).await;
        until(reader, "Browser").await;

        // One page is put in the place of another.
        let page = |seat: usize| {
            let programs = RunCommand::Programs;
            let answer = handle.request(&key(seat), Command::Run(programs));
            async move {
                let Ok(Reply::Programs(programs)) = answer.await else { panic!("no programs") };
                programs.into_iter().find(|it| it.name == "Browser").unwrap().windows.concat()
            }
        };
        assert!(page(other_reader).await.starts_with(PAGES[2].1));
        order(other_reader, follow("Rivers project")).await;
        let end = Instant::now() + PATIENCE;
        while !page(other_reader).await.starts_with(PAGES[0].1) {
            assert!(Instant::now() < end, "the other page is still there");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        order(other_reader, RulesOrder::TakeAway).await;
        while !page(other_reader).await.starts_with(PAGES[2].1) {
            assert!(Instant::now() < end, "their own page never comes back");
            tokio::time::sleep(Duration::from_millis(5)).await;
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
            let mut picture = lesson.class.screens.picture(seat).unwrap();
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
        let end = Instant::now() + PATIENCE;
        while !(0..CLASS.len()).all(|seat| sees(seat) == (has_seat(seat) == Seat::Watching)) {
            assert!(Instant::now() < end, "not everyone sees it");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        handle.stop_sharing();
        let end = Instant::now() + PATIENCE;
        while (0..CLASS.len()).any(sees) {
            assert!(Instant::now() < end, "it is still there");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        lesson.class.stop().await;
        drop(handle);
        lesson.console.stop().await;
    }
}
