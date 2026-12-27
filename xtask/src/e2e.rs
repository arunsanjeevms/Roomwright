//! A whole classroom on this PC: one console core and many student programs, each
//! a process of its own with a made-up student. Everything stays on loopback.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    io::{BufRead, BufReader},
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Child, Command as Process, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, bail, ensure};
use roomwright_console::pictures::{Pictures, Signals, WALL};
use rw_console::{Console, ConsoleConfig, ConsoleEvent, ConsoleHandle, ConsoleSettings, LinkState};
use rw_link::Identity;
use rw_proto::{
    Command, Hold, Letter, LetterKind, MessageId, MonitorChoice, PublicKey, Role, TalkCommand,
    WallOptions,
};
use rw_store::SettingsFile;
use rw_win::usage::{self, Usage};
use tempfile::TempDir;
use tokio::{sync::mpsc, time::timeout};

use crate::{build, root};

const PATIENCE: Duration = Duration::from_secs(60);
/// How often something short is timed.
const ROUNDS: u64 = 21;

#[derive(clap::Args)]
pub struct Options {
    /// How many student PCs.
    #[arg(long, default_value_t = 30)]
    students: u32,
    /// How long to measure, in seconds.
    #[arg(long, default_value_t = 15)]
    seconds: u64,
    /// Use the optimised programs.
    #[arg(long)]
    release: bool,
    /// Also write the results here.
    #[arg(long)]
    report: Option<PathBuf>,
}

pub fn run(options: Options) -> anyhow::Result<()> {
    build(&["roomwright-student", "roomwright-agent"], options.release, None)?;
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let report = runtime.block_on(classroom(&options))?;
    if let Some(path) = &options.report {
        std::fs::write(path, report)?;
    }
    Ok(())
}

/// One student PC. It ends when this is dropped.
struct Student {
    number: u32,
    process: Child,
    address: SocketAddr,
}

impl Drop for Student {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Student {
    fn start(
        program: &Path,
        folder: &Path,
        number: u32,
        enrolment: Option<&Path>,
        listen: SocketAddr,
    ) -> anyhow::Result<Self> {
        let mut command = Process::new(program);
        command
            .arg("try")
            .arg("--folder")
            .arg(folder.join(format!("student-{number}")))
            .args(["--simulate", &number.to_string()])
            .args(["--name", &format!("LAB-{number:02}")])
            .args(["--listen", &listen.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if let Some(file) = enrolment {
            command.arg("--enrol").arg(file);
        }
        let mut process = command.spawn().context("starting a student")?;
        let mut line = String::new();
        let output = process.stdout.take().context("no output")?;
        BufReader::new(output).read_line(&mut line)?;
        let address = line.trim().rsplit(' ').next().and_then(|address| address.parse().ok());
        let Some(address) = address else { bail!("student {number} did not start: {line}") };
        Ok(Self { number, process, address })
    }

    /// Ends it the way Windows shuts a service down.
    fn close(mut self) -> anyhow::Result<bool> {
        drop(self.process.stdin.take());
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if let Some(status) = self.process.try_wait()? {
                return Ok(status.success());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(false)
    }
}

struct Teacher {
    console: Console,
    handle: ConsoleHandle,
    events: mpsc::UnboundedReceiver<ConsoleEvent>,
    links: HashMap<PublicKey, LinkState>,
    arrived: Arc<AtomicU64>,
    pictures: Pictures,
}

impl Teacher {
    async fn start(folder: PathBuf) -> anyhow::Result<Self> {
        std::fs::create_dir_all(&folder)?;
        SettingsFile::new(folder.join("console.toml")).save(&ConsoleSettings {
            display_name: "Ms Okonkwo".into(),
            school: "Hill Road".into(),
            ..ConsoleSettings::default()
        })?;
        let signals = Signals { ready: Box::new(|| ()), refresh: Box::new(|_, _| ()) };
        let pictures = Pictures::start(signals)?;
        let arrived = Arc::new(AtomicU64::new(0));
        let (decode, count) = (pictures.handler(), Arc::clone(&arrived));
        let media = Arc::new(move |pc, connection, packet| {
            count.fetch_add(1, Ordering::Relaxed);
            decode(pc, connection, packet);
        });
        let config = ConsoleConfig { folder, listen: None };
        let (console, events) = Console::start(config, Identity::generate()?, media).await?;
        let handle = console.handle();
        Ok(Self { console, handle, events, links: HashMap::new(), arrived, pictures })
    }

    fn online(&self) -> Vec<PublicKey> {
        let online = self.links.iter().filter(|(_, state)| **state == LinkState::Online);
        online.map(|(pc, _)| *pc).collect()
    }

    /// Follows events until something is true.
    async fn until(
        &mut self,
        what: &str,
        mut check: impl FnMut(&Self, Option<&ConsoleEvent>) -> bool,
    ) -> anyhow::Result<Duration> {
        let since = Instant::now();
        while !check(self, None) {
            let left = PATIENCE.saturating_sub(since.elapsed());
            let event = timeout(left, self.events.recv()).await;
            let event = event.with_context(|| format!("gave up waiting until {what}"))?;
            let event = event.context("the console stopped")?;
            if let ConsoleEvent::Link { pc, state, connection } = &event {
                self.links.insert(*pc, *state);
                self.pictures.link(*pc, *connection, *state == LinkState::Online);
            }
            if check(self, Some(&event)) {
                break;
            }
        }
        Ok(since.elapsed())
    }
}

async fn classroom(options: &Options) -> anyhow::Result<String> {
    let place = TempDir::new()?;
    let kind = if options.release { "release" } else { "debug" };
    let program = root()?.join("target").join(kind).join("roomwright-student.exe");
    let count = options.students as usize;
    let mut report = String::new();
    let mut note = |what: &str, result: String| {
        let line = format!("{what:<58} {result}");
        println!("{line}");
        let _ = writeln!(report, "{line}");
    };
    note("Student processes", format!("{count} ({kind} build)"));
    let own_kind = if cfg!(debug_assertions) { "debug" } else { "release" };
    note("Console core", format!("inside this program ({own_kind} build)"));

    let mut teacher = Teacher::start(place.path().join("console")).await?;
    let enrolment = place.path().join("room.rwenrol");
    let file = teacher.handle.create_enrolment(Role::Teacher, 1, vec![])?;
    std::fs::write(&enrolment, file.to_text()?)?;

    let anywhere = SocketAddr::from(([127, 0, 0, 1], 0));
    let since = Instant::now();
    let mut students = Vec::new();
    for number in 1..=options.students {
        let student = Student::start(&program, place.path(), number, Some(&enrolment), anywhere)?;
        students.push(student);
    }
    note("All programs started after", seconds(since.elapsed()));

    let since = Instant::now();
    let joining = students.iter().map(|student| {
        let (handle, address) = (teacher.handle.clone(), student.address.to_string());
        tokio::spawn(async move { handle.add_by_address(address).await })
    });
    for joined in joining.collect::<Vec<_>>() {
        joined.await??;
    }
    teacher.until("everyone is connected", |t, _| t.online().len() == count).await?;
    note("Everyone enrolled and connected after", seconds(since.elapsed()));

    let wall = WallOptions {
        stream: WALL,
        monitor: MonitorChoice::Primary,
        interval_ms: 1000,
        max_width: 320,
        max_height: 200,
        quality: 60,
    };
    let everyone = teacher.online();
    let since = Instant::now();
    for pc in &everyone {
        teacher.handle.set_wall(pc, Some(wall));
    }
    let mut seen = HashSet::new();
    while seen.len() < count {
        ensure!(since.elapsed() < PATIENCE, "only {} PCs sent a picture", seen.len());
        tokio::time::sleep(Duration::from_millis(10)).await;
        let new = teacher.pictures.take().into_iter();
        seen.extend(new.filter(|(_, shown)| shown.picture.is_some()).map(|((pc, _), _)| pc));
    }
    note("First picture of everyone after", seconds(since.elapsed()));

    measure(options, &teacher, &students, &mut note).await?;
    hold_and_talk(&mut teacher, &everyone, &mut note).await?;
    recover(&mut teacher, &mut students, &program, place.path(), &mut note).await?;
    refuse_strangers(place.path(), &students, &program, &mut note).await?;

    let since = Instant::now();
    let closing = students
        .into_iter()
        .map(|student| std::thread::spawn(move || (student.number, student.close())));
    for closed in closing.collect::<Vec<_>>() {
        let (number, clean) = closed.join().map_err(|_| anyhow::anyhow!("a thread failed"))?;
        ensure!(clean?, "student {number} did not close cleanly");
    }
    teacher.until("everyone is gone", |t, _| t.online().is_empty()).await?;
    note("Everyone closed cleanly after", seconds(since.elapsed()));
    let Teacher { console, handle, .. } = teacher;
    drop(handle);
    console.stop().await;
    Ok(report)
}

/// What a steady lesson costs.
async fn measure(
    options: &Options,
    teacher: &Teacher,
    students: &[Student],
    note: &mut impl FnMut(&str, String),
) -> anyhow::Result<()> {
    let of_students = || -> anyhow::Result<Vec<Usage>> {
        students.iter().map(|student| Ok(usage::of(&student.process)?)).collect()
    };
    let (since, console, before) = (Instant::now(), usage::own()?, of_students()?);
    let pictures = teacher.arrived.load(Ordering::Relaxed);
    let (mut worst, end) = (console.memory, since + Duration::from_secs(options.seconds));
    while Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(250)).await;
        drop(teacher.pictures.take());
        worst = worst.max(usage::own()?.memory);
    }
    let (after, console_after) = (of_students()?, usage::own()?);
    let time = since.elapsed().as_secs_f64();
    let pictures = teacher.arrived.load(Ordering::Relaxed) - pictures;
    let cores = std::thread::available_parallelism()?.get() as f64;
    // As the Task Manager shows it: a share of all cores together.
    let share = |from: Usage, to: Usage| {
        (to.processor - from.processor).as_secs_f64() / time / cores * 100.0
    };
    let each = before.iter().zip(&after).map(|(from, to)| share(*from, *to));
    let average = each.sum::<f64>() / students.len() as f64;
    let largest = after.iter().map(|usage| usage.memory).max().unwrap_or_default();
    let rate = pictures as f64 / time / students.len() as f64;
    note("Measured for", format!("{time:.0} s, one picture a second wanted"));
    note("Pictures from each PC", format!("{rate:.2} a second"));
    note("Console core: processor", format!("{:.1}% of this PC", share(console, console_after)));
    note("Console core: most memory", megabytes(worst));
    note("One student: processor", format!("{average:.2}% of this PC"));
    note("One student: most memory", megabytes(largest));
    ensure!(rate > 0.9, "pictures arrive too slowly");
    Ok(())
}

async fn hold_and_talk(
    teacher: &mut Teacher,
    everyone: &[PublicKey],
    note: &mut impl FnMut(&str, String),
) -> anyhow::Result<()> {
    let held = Hold { lock_input: true, eyes_up: Some("Look at me".into()) };
    let (mut locked, mut released, mut asked) = (Vec::new(), Vec::new(), Vec::new());
    for round in 1..=ROUNDS {
        locked.push(teacher.hold(everyone, held.clone()).await?);
        released.push(teacher.hold(everyone, Hold::default()).await?);
        asked.push(teacher.ask(everyone, MessageId(round)).await?);
    }
    for (what, mut times) in [
        ("Everyone locked with eyes up after", locked),
        ("Everyone released after", released),
        ("A question delivered to everyone after", asked),
    ] {
        times.sort();
        let middle = seconds(times[times.len() / 2]);
        note(what, format!("{middle} (the middle one of {ROUNDS})"));
    }
    Ok(())
}

impl Teacher {
    /// How long it takes from the click until every PC has said that it is done.
    async fn hold(&mut self, everyone: &[PublicKey], hold: Hold) -> anyhow::Result<Duration> {
        let since = Instant::now();
        let wanted = !hold.is_nothing();
        for pc in everyone {
            self.handle.set_hold(pc, hold.clone());
        }
        let mut done = HashSet::new();
        self.until("everyone is locked or released", |_, event| {
            if let Some(ConsoleEvent::Status { pc, status }) = event
                && status.locked == wanted
                && status.eyes_up == wanted
            {
                done.insert(*pc);
            }
            done.len() == everyone.len()
        })
        .await?;
        Ok(since.elapsed())
    }

    /// How long it takes until a question is on every screen.
    async fn ask(&self, everyone: &[PublicKey], id: MessageId) -> anyhow::Result<Duration> {
        let choices = vec!["Yes".into(), "No".into()];
        let kind = LetterKind::Question { choices, several: false, own_words: false };
        let letter = Letter { id, text: "Are you ready?".into(), kind };
        let since = Instant::now();
        let asking = everyone.iter().map(|pc| {
            let (handle, pc, letter) = (self.handle.clone(), *pc, letter.clone());
            let command = Command::Talk(TalkCommand::Send(letter));
            tokio::spawn(async move { handle.request(&pc, command).await })
        });
        for asked in asking.collect::<Vec<_>>() {
            asked.await??;
        }
        let time = since.elapsed();
        for pc in everyone {
            self.handle.request(pc, Command::Talk(TalkCommand::Withdraw(id))).await?;
        }
        Ok(time)
    }
}

/// Kills some students without warning and starts them again.
async fn recover(
    teacher: &mut Teacher,
    students: &mut [Student],
    program: &Path,
    folder: &Path,
    note: &mut impl FnMut(&str, String),
) -> anyhow::Result<()> {
    let count = students.len();
    let some = count.div_ceil(10);
    let since = Instant::now();
    for student in &mut students[..some] {
        student.process.kill()?;
        student.process.wait()?;
    }
    teacher.until("a killed PC is missed", |t, _| t.online().len() == count - some).await?;
    note(&format!("{some} killed without warning, noticed after"), seconds(since.elapsed()));
    for student in &mut students[..some] {
        // Without the enrolment file: the console has to know it by its key.
        *student = Student::start(program, folder, student.number, None, student.address)?;
    }
    let time = teacher.until("they are back", |t, _| t.online().len() == count).await?;
    note("Started again and back after", seconds(time));
    Ok(())
}

async fn refuse_strangers(
    folder: &Path,
    students: &[Student],
    program: &Path,
    note: &mut impl FnMut(&str, String),
) -> anyhow::Result<()> {
    let Some(student) = students.last() else {
        return Ok(());
    };
    let stranger = Teacher::start(folder.join("stranger")).await?;
    let refused = stranger.handle.add_by_address(student.address.to_string()).await;
    ensure!(refused.is_err(), "a console without an enrolment got in");
    note("A console that isn't enrolled", "refused".into());

    let anywhere = SocketAddr::from(([127, 0, 0, 1], 0));
    let unknown = Student::start(program, folder, 1000, None, anywhere)?;
    let refused = stranger.handle.add_by_address(unknown.address.to_string()).await;
    ensure!(refused.is_err(), "a PC without an enrolment was added");
    note("A PC that isn't enrolled", "refused".into());
    Ok(())
}

fn seconds(time: Duration) -> String {
    match time.as_secs_f64() {
        short if short < 0.1 => format!("{:.1} ms", short * 1000.0),
        long => format!("{long:.2} s"),
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{} MB", bytes / 1024 / 1024)
}
