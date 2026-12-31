//! Tries the half for student PCs on a real Windows: the finished installer puts it
//! there, a console uses it as a teacher would, and the uninstaller takes it away again.
//!
//! It adds a service and a firewall rule, locks the keyboard for moments and sets rules.
//! So it only runs on a PC that is there for tests, such as the ones that GitHub lends
//! out and throws away afterwards.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command as Process, Stdio},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use anyhow::{Context, bail, ensure};
use rw_console::{
    Collection, ConsoleEvent, HandOut, Pickup, RecordingSettings, RulesOrder, Sorting,
};
use rw_media::{Frame, jpeg};
use rw_policy::{
    apps::{AppPattern, AppPolicy, ListMode},
    ruleset::{DeviceRules, RuleSet, ScreenRules},
    sites::{SitePattern, SitePolicy},
};
use rw_proto::{
    Blocked, Codec, Command, HelpCommand, Hold, InputEvent, KeyStep, Launch, Letter, LetterKind,
    LookCommand, MessageId, Modifiers, MonitorChoice, PointerButton, Power, PowerAction,
    PowerState, PublicKey, Reply, Role, RunCommand, ScreenState, Shell, SiteDetail, StudentStatus,
    TalkCommand, TerminalCommand, TerminalEvent, TerminalId, TerminalSize, UsageSettings,
    ViewOptions, WallOptions,
    files::{Afterwards, Folder, IfThere, Location},
};
use rw_win::{accounts, usage::CostWatcher};
use tempfile::TempDir;

use crate::e2e::{Teacher, moved, share};

mod server;

use roomwright_console::pictures::{CLOSE_UP, WALL};
use server::Guest;

/// Installs, repairs and removes everything without a console.
const SCRIPT: &str = include_str!("../../tools/check-student.ps1");
const PORT: u16 = 47800;
/// Where Windows and browsers read what is allowed. Afterwards everything here has to be
/// as it was.
const POLICIES: [&str; 5] = [
    r"HKLM\SOFTWARE\Policies",
    r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies",
    r"HKCU\SOFTWARE\Policies",
    r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies",
    r"HKLM\SYSTEM\CurrentControlSet\Services\Spooler",
];
/// Every browser looks for such names on this PC, without asking a name server.
const BLOCKED: &str = "games.localhost";
const ALLOWED: &str = "rivers.localhost";
const TERMINAL: TerminalId = TerminalId(1);
/// What a teacher types for the student. Every keyboard layout lacks some of it.
const TYPED: &str = "Grüße, 10 € für Zoë!";
/// Writes a new line about 30 times a second, and ends by itself.
const MOVING: &str = "-NoProfile -Command \"$end = (Get-Date).AddSeconds(20); \
    while ((Get-Date) -lt $end) { Get-ChildItem C:\\Windows | Out-String -Stream | \
    ForEach-Object { $_; Start-Sleep -Milliseconds 20 } }\"";

#[derive(clap::Args)]
pub struct Options {
    /// The finished installer.
    setup: PathBuf,
    /// Where pictures of the screen go, to look at them afterwards.
    #[arg(long)]
    pictures: PathBuf,
    /// Agrees to all of this.
    #[arg(long)]
    this_pc_is_for_tests: bool,
}

pub fn run(options: Options) -> anyhow::Result<()> {
    ensure!(
        options.this_pc_is_for_tests,
        "this changes the PC. Add --this-pc-is-for-tests if that is all right"
    );
    ensure!(accounts::is_elevated(), "this needs an administrator");
    fs::create_dir_all(&options.pictures)?;
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    runtime.block_on(check(&options))
}

/// Says how each thing went, and goes on after a failure.
#[derive(Default)]
struct Notes {
    failed: u32,
}

impl Notes {
    fn say(&mut self, what: &str, went: anyhow::Result<String>) {
        match went {
            Ok(detail) if detail.is_empty() => println!("ok    {what}"),
            Ok(detail) => println!("ok    {what}: {detail}"),
            Err(problem) => {
                self.failed += 1;
                println!("FAIL  {what}: {problem:#}");
            }
        }
    }
}

struct Lesson<'a> {
    teacher: Teacher,
    pc: PublicKey,
    /// What Windows was told before there were any rules.
    usual: String,
    pictures: PathBuf,
    folder: &'a Path,
    guest: Option<Guest>,
}

async fn check(options: &Options) -> anyhow::Result<()> {
    let place = TempDir::new()?;
    let teacher = Teacher::start(place.path().join("console")).await?;
    let enrolment = place.path().join("room.rwenrol");
    let file = teacher.handle.create_enrolment(Role::Admin, 1, vec![])?;
    fs::write(&enrolment, file.to_text()?)?;
    for (program, arguments) in [("cmd", &["/c", "ver"][..]), ("query", &["session"])] {
        println!("{}", output(program, arguments).unwrap_or_default().trim());
    }
    let mut notes = Notes::default();

    println!("\n=== Installing and removing, by script");
    let script = place.path().join("check-student.ps1");
    fs::write(&script, SCRIPT)?;
    let went = Process::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg("-Setup")
        .arg(&options.setup)
        .arg("-Enrolment")
        .arg(&enrolment)
        .arg("-ThisPcIsForTests")
        .status()?;
    notes.say(
        "the script finds nothing wrong",
        went.success().then(String::new).context("see above"),
    );

    println!("\n=== A lesson");
    let before = policies();
    let installed = Process::new(&options.setup)
        .args(["--student", "--silent", "--enrol"])
        .arg(&enrolment)
        .status()?;
    ensure!(installed.success(), "it could not be installed: {installed}");
    let address = SocketAddr::from(([127, 0, 0, 1], PORT));
    let mut lesson = Lesson {
        teacher,
        pc: PublicKey([0; 32]),
        usual: settled().await,
        pictures: options.pictures.clone(),
        folder: place.path(),
        guest: None,
    };
    let joined = lesson.join(address).await;
    let is_there = joined.is_ok();
    notes.say("the console finds the PC", joined);
    if is_there {
        lesson.teach(&mut notes).await;
    }

    println!("\n=== Removing it while rules apply");
    let program = Path::new(&std::env::var("ProgramFiles")?).join("Roomwright");
    let removed = Process::new(program.join("roomwright-uninstall.exe"))
        .args(["--student", "--silent"])
        .status()?;
    notes.say("it succeeds", removed.success().then(String::new).context("it did not"));
    let gone = eventually(20, || !program.exists()).await;
    notes.say("its folder is gone", gone.then(String::new).context("it is still there"));
    notes.say("Windows is as it was before", same(&before, &policies()));
    notes.say("the internet can be reached", internet().map(|time| format!("{time:.0?}")));

    let Lesson { teacher, guest, .. } = lesson;
    if let Some(guest) = guest {
        notes.say("so it is for who worked here from elsewhere", guest.say_goodbye());
    }
    let Teacher { console, handle, .. } = teacher;
    drop(handle);
    console.stop().await;
    ensure!(notes.failed == 0, "{} checks failed", notes.failed);
    println!("\nEverything is fine");
    Ok(())
}

impl Lesson<'_> {
    async fn join(&mut self, address: SocketAddr) -> anyhow::Result<String> {
        self.teacher.handle.add_by_address(address.to_string()).await?;
        self.teacher.until("the PC is connected", |t, _| !t.online().is_empty()).await?;
        self.pc = self.teacher.online()[0];
        let known = self.teacher.handle.settings().pcs;
        Ok(known.first().map(|pc| pc.name.clone()).unwrap_or_default())
    }

    async fn teach(&mut self, notes: &mut Notes) {
        notes.say("somebody is signed in, and the screen is live", self.see_who_is_there().await);
        notes.say("a picture of the screen", self.desktop().await);
        notes.say("the small picture on the desk", self.wall(500).await);
        notes.say("what it costs while nothing happens", self.rest().await);
        notes.say("a close-up of something that moves", self.close_up().await);
        notes.say("eyes up covers the screen", self.eyes_up().await);
        notes.say("a message is on the screen", self.message().await);
        notes.say("windows go away for the desktop", self.no_windows().await);
        notes.say("the screensaver", self.screensaver().await);
        notes.say("notes for reports begin", self.begin_notes());
        notes.say("a program opens", self.open("notepad.exe").await);
        notes.say("typing for the student, and the clipboard", self.help().await);
        notes.say("a program closes", self.close("notepad.exe").await);
        notes.say("the command line", self.command_line().await);
        notes.say("handing out, collecting and deleting", self.files().await);
        notes.say("recording", self.record().await);
        notes.say("the notes have arrived", self.read_notes().await);
        notes.say("the PC report", self.report().await);
        notes.say("the equipment", self.equipment());
        notes.say("the sound", self.sound().await);
        notes.say("a countdown that is called off", self.countdown().await);
        self.others(notes).await;
        let browsers = Browsers::find();
        notes.say("every browser opens pages", browsers.and_then(|all| all.open_pages(true)));
        notes.say("rules hold", self.rules().await);
        let browsers = Browsers::find();
        notes.say("browsers keep to them", browsers.and_then(|all| all.open_pages(false)));
        notes.say("rules end", self.no_rules().await);
        let browsers = Browsers::find();
        notes.say("browsers know that", browsers.and_then(|all| all.open_pages(true)));
        notes.say("rules outlive the service", self.rules_after_a_crash().await);
        // Nobody can sign in here again, so this comes last.
        notes.say("Windows is locked, and that screen stays private", self.lock().await);
    }

    fn status(&self) -> StudentStatus {
        self.teacher.statuses.get(&self.pc).cloned().unwrap_or_default()
    }

    async fn ask(&self, command: Command) -> anyhow::Result<Reply> {
        Ok(self.teacher.handle.request(&self.pc, command).await?)
    }

    async fn see_who_is_there(&mut self) -> anyhow::Result<String> {
        let pc = self.pc;
        self.teacher
            .until("the screen is live", |t, _| {
                t.statuses.get(&pc).is_some_and(|status| {
                    status.user.is_some()
                        && status.screen == ScreenState::Live
                        && !status.monitors.is_empty()
                })
            })
            .await
            .with_context(|| format!("{:?}", self.status()))?;
        let status = self.status();
        let user = status.user.unwrap_or_default();
        Ok(format!("{user}, administrator: {}, {:?}", status.is_admin, status.monitors))
    }

    /// Takes a picture of the screen, and keeps it for people to look at.
    async fn picture(&self, name: &str) -> anyhow::Result<Frame> {
        let command = Command::Look(LookCommand::Snapshot(MonitorChoice::Primary));
        let Reply::Snapshot(picture) = self.ask(command).await? else { bail!("no picture came") };
        fs::write(self.pictures.join(format!("{name}.jpg")), &picture)?;
        Ok(jpeg::decode(&picture, 64_000_000)?)
    }

    /// Whether something new can be seen since an earlier picture.
    async fn has_changed(&self, name: &str, before: &Frame) -> anyhow::Result<String> {
        let after = self.picture(name).await?;
        let share = changed(before, &after);
        ensure!(share > 0.5, "only {share:.2}% of the screen look different");
        Ok(format!("{share:.1}% of the screen look different"))
    }

    async fn desktop(&self) -> anyhow::Result<String> {
        // Windows takes its time when somebody signs in for the first time.
        let end = Instant::now() + Duration::from_secs(60);
        let (picture, plain) = loop {
            let picture = self.picture("1-desktop").await?;
            let plain = plain(&picture);
            if plain < 99.9 {
                break (picture, plain);
            }
            ensure!(Instant::now() < end, "it shows nothing but one colour");
            tokio::time::sleep(Duration::from_secs(1)).await;
        };
        Ok(format!("{} × {}, {plain:.0}% have one colour", picture.width, picture.height))
    }

    async fn wall(&self, interval_ms: u32) -> anyhow::Result<String> {
        let wall = WallOptions {
            stream: WALL,
            monitor: MonitorChoice::Primary,
            interval_ms,
            max_width: 320,
            max_height: 200,
            quality: 60,
        };
        self.teacher.handle.set_wall(&self.pc, Some(wall));
        let since = Instant::now();
        loop {
            let shown = self.teacher.pictures.take().into_values().find_map(|shown| shown.picture);
            if let Some(picture) = shown {
                let (width, height) = (picture.width(), picture.height());
                return Ok(format!("{width} × {height} after {:.0?}", since.elapsed()));
            }
            ensure!(since.elapsed() < Duration::from_secs(10), "none came");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// What the student's half needs of a PC that is on the wall, with nobody at it.
    async fn rest(&self) -> anyhow::Result<String> {
        self.wall(1000).await?;
        tokio::time::sleep(Duration::from_secs(5)).await;
        let mut watcher = CostWatcher::default();
        let mut look = || -> anyhow::Result<Vec<_>> {
            let mut all = watcher.look()?;
            all.retain(|cost| {
                ["roomwright-student.exe", "roomwright-agent.exe"].contains(&&*cost.file)
            });
            ensure!(all.len() == 2, "{} programs run instead of two", all.len());
            Ok(all)
        };
        let (since, before) = (Instant::now(), look()?);
        tokio::time::sleep(Duration::from_secs(20)).await;
        let (time, after) = (since.elapsed().as_secs_f64(), look()?);
        let (mut processor, mut memory) = (0.0, 0);
        for now in &after {
            let earlier = before.iter().find(|cost| cost.process == now.process);
            let earlier = earlier.context("one of them was started again")?;
            processor += share(earlier.usage, now.usage, time);
            memory += now.usage.memory;
        }
        ensure!(processor < 3.0, "it takes {processor:.2}% of the processor");
        Ok(format!("{processor:.2}% of the processor, {} MB", memory / 1024 / 1024))
    }

    /// Lines run through a window, and the teacher looks at them in the best quality.
    async fn close_up(&self) -> anyhow::Result<String> {
        let launch = Launch { what: "powershell.exe".into(), arguments: MOVING.into() };
        self.ask(Command::Run(RunCommand::Open(launch))).await?;
        tokio::time::sleep(Duration::from_secs(5)).await;
        let view = ViewOptions {
            stream: CLOSE_UP,
            monitor: MonitorChoice::Primary,
            max_fps: 20,
            max_width: 5760,
            max_height: 2160,
            quality: 88,
            codec: Codec::H264,
            for_class: false,
        };
        let open = Command::Look(LookCommand::OpenView(view));
        self.ask(open).await?;
        tokio::time::sleep(Duration::from_secs(3)).await;
        let key = (self.pc, CLOSE_UP);
        self.teacher.pictures.take();
        let (since, mut count, mut size) = (Instant::now(), 0, None);
        while since.elapsed() < Duration::from_secs(8) {
            tokio::time::sleep(Duration::from_millis(5)).await;
            if let Some(shown) = self.teacher.pictures.take().remove(&key) {
                count += shown.count;
                size = shown.picture.map(|it| (it.width(), it.height())).or(size);
            }
        }
        let rate = f64::from(count) / since.elapsed().as_secs_f64();
        let picture = self.picture("1-moving").await;
        self.ask(Command::Look(LookCommand::CloseView(CLOSE_UP))).await?;
        // The window goes away by itself, and the next check wants an empty screen.
        tokio::time::sleep(Duration::from_secs(10)).await;
        picture?;
        let (width, height) = size.context("no picture came")?;
        ensure!(rate >= 10.0, "only {rate:.1} pictures a second");
        Ok(format!("{width} × {height}, {rate:.1} pictures a second"))
    }

    async fn hold(&mut self, hold: Hold) -> anyhow::Result<Duration> {
        let (pc, wanted) = (self.pc, (hold.lock_input, hold.eyes_up.is_some()));
        self.teacher.handle.set_hold(&pc, hold);
        self.teacher
            .until("the PC is held or free", |t, _| {
                let status = t.statuses.get(&pc);
                status.is_some_and(|status| (status.locked, status.eyes_up) == wanted)
            })
            .await
    }

    async fn eyes_up(&mut self) -> anyhow::Result<String> {
        self.start_menu().await?;
        let words = Some("Eyes up, please".to_owned());
        let held = self.hold(Hold { lock_input: true, eyes_up: words }).await?;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let picture = self.picture("2-eyes-up").await;
        let free = self.hold(Hold::default()).await?;
        let plain = plain(&picture?);
        ensure!((60.0..99.9).contains(&plain), "{plain:.1}% of the screen have one colour");
        Ok(format!("after {held:.0?}, and gone after {free:.0?}; {plain:.0}% have one colour"))
    }

    /// Opens it, because it lies above all windows, unless it is open already.
    async fn start_menu(&mut self) -> anyhow::Result<()> {
        let pc = self.pc;
        let is_open = |status: &StudentStatus| {
            status.active_app.as_ref().is_some_and(|app| {
                let app = app.to_lowercase();
                app.contains("start") || app.contains("search")
            })
        };
        for _ in 0..3 {
            if is_open(&self.status()) {
                break;
            }
            let modifiers = Modifiers { control: true, ..Modifiers::default() };
            let keys = vec![KeyStep::Press { modifiers, key: 0x1B }];
            self.ask(Command::Help(HelpCommand::PressKeys(keys))).await?;
            let opens = self
                .teacher
                .until("the Start menu is open", |t, _| t.statuses.get(&pc).is_some_and(is_open));
            let _ = tokio::time::timeout(Duration::from_secs(8), opens).await;
        }
        self.picture("2-start-menu").await?;
        let front = self.status().active_app;
        ensure!(is_open(&self.status()), "the Start menu does not open: {front:?}");
        Ok(())
    }

    async fn message(&self) -> anyhow::Result<String> {
        let (id, text) = (MessageId(1), "Five more minutes.".to_owned());
        let kind = LetterKind::Message { keep_open: true, lock_input: false };
        let before = self.picture("3-before").await?;
        self.ask(Command::Talk(TalkCommand::Send(Letter { id, text, kind }))).await?;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let seen = self.has_changed("3-message", &before).await;
        self.ask(Command::Talk(TalkCommand::Withdraw(id))).await?;
        seen
    }

    async fn programs(&self) -> anyhow::Result<Vec<rw_proto::RunningProgram>> {
        match self.ask(Command::Run(RunCommand::Programs)).await? {
            Reply::Programs(programs) => Ok(programs),
            other => bail!("that isn't a list of programs: {other:?}"),
        }
    }

    /// Whether a program is there within some seconds, with a window.
    async fn runs(&self, file: &str, wanted: bool) -> anyhow::Result<()> {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let programs = self.programs().await?;
            let is_it = |program: &rw_proto::RunningProgram| {
                program.file.eq_ignore_ascii_case(file) && !program.windows.is_empty()
            };
            if programs.iter().any(is_it) == wanted {
                return Ok(());
            }
            let names: Vec<_> = programs.iter().map(|program| program.file.as_str()).collect();
            ensure!(Instant::now() < end, "{file} there: {}. {names:?}", !wanted);
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    async fn open(&self, file: &str) -> anyhow::Result<String> {
        let launch = Launch { what: file.into(), arguments: String::new() };
        self.ask(Command::Run(RunCommand::Open(launch))).await?;
        self.runs(file, true).await?;
        let programs = self.programs().await?;
        let shown = programs.iter().filter(|program| !program.windows.is_empty());
        Ok(format!("these are there: {:?}", shown.map(|program| &program.file).collect::<Vec<_>>()))
    }

    async fn close(&self, file: &str) -> anyhow::Result<String> {
        let close = RunCommand::Close { file: file.into(), force: true };
        self.ask(Command::Run(close)).await?;
        self.runs(file, false).await?;
        Ok(String::new())
    }

    /// Types into the program in front, copies it there, and reads the clipboard.
    async fn help(&mut self) -> anyhow::Result<String> {
        let (handle, pc) = (self.teacher.handle.clone(), self.pc);
        let input = |event| handle.send_input(&pc, event);
        let clipboard =
            async || match handle.request(&pc, Command::Help(HelpCommand::GetClipboard)).await? {
                Reply::Clipboard(text) => Ok(text),
                other => bail!("that isn't a clipboard: {other:?}"),
            };
        self.ask(Command::Help(HelpCommand::SetClipboard("nothing yet".into()))).await?;
        ensure!(clipboard().await? == "nothing yet", "the clipboard doesn't keep anything");
        self.ask(Command::Help(HelpCommand::TakeControl(MonitorChoice::Primary))).await?;
        tokio::time::sleep(Duration::from_secs(2)).await;
        // All other windows are out of the way, but this one need not have the keyboard.
        let (x, y) = (u16::MAX / 2, u16::MAX / 2);
        for down in [true, false] {
            input(InputEvent::Button { button: PointerButton::Left, down, x, y });
        }
        let is_in_front = |status: &StudentStatus| {
            status.active_app.as_ref().is_some_and(|app| app.to_lowercase().contains("notepad"))
        };
        let in_front = self
            .teacher
            .until("the program is in front", |t, _| t.statuses.get(&pc).is_some_and(is_in_front));
        let in_front = in_front.await;
        let front = self.status().active_app;
        TYPED.chars().for_each(|letter| input(InputEvent::Text(letter)));
        tokio::time::sleep(Duration::from_secs(1)).await;
        let picture = self.picture("4-helping").await;
        // Ctrl+A and Ctrl+C.
        for key in [0x41, 0x43] {
            for (key, down) in [(0x11, true), (key, true), (key, false), (0x11, false)] {
                input(InputEvent::Key { key, down });
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        let copied = clipboard().await;
        self.ask(Command::Help(HelpCommand::EndControl)).await?;
        picture?;
        let copied = copied?;
        // Notes look only every five seconds at what is in front.
        tokio::time::sleep(Duration::from_secs(6)).await;
        in_front
            .with_context(|| format!("{front:?} was there, and got {} letters", copied.len()))?;
        let short: String = copied.chars().take(200).collect();
        ensure!(copied.trim_end() == TYPED, "{front:?} was in front, and “{short}” arrived");
        Ok(copied)
    }

    async fn no_windows(&self) -> anyhow::Result<String> {
        // A notice about the page file, which Windows shows on some of GitHub's PCs, stays.
        let _ = output("taskkill", &["/f", "/im", "SystemPropertiesPerformance.exe"]);
        self.ask(Command::Run(RunCommand::ShowDesktop)).await?;
        tokio::time::sleep(Duration::from_secs(1)).await;
        self.picture("3-no-windows").await?;
        Ok(String::new())
    }

    /// Not every PC has one that may be used. Then it has to say so.
    async fn screensaver(&self) -> anyhow::Result<String> {
        match self.ask(Command::Run(RunCommand::Screensaver(true))).await {
            Ok(_) => {
                tokio::time::sleep(Duration::from_secs(2)).await;
                self.picture("3-screensaver").await?;
                self.ask(Command::Run(RunCommand::Screensaver(false))).await?;
                Ok("began and ended".into())
            }
            Err(problem) => Ok(format!("refused, because {problem}")),
        }
    }

    fn begin_notes(&self) -> anyhow::Result<String> {
        let settings = UsageSettings {
            programs: true,
            sites: SiteDetail::Names,
            processes: true,
            keep_days: 1,
        };
        self.teacher.handle.set_usage(settings, 1)?;
        Ok(String::new())
    }

    async fn read_notes(&self) -> anyhow::Result<String> {
        let handle = &self.teacher.handle;
        let read = || {
            handle.collect_usage();
            let mut seen = Vec::new();
            let _ =
                handle.read_usage(0..i64::MAX, |note| seen.push(format!("{:?}", note.note.used)));
            seen
        };
        let has_it = || read().iter().any(|used| used.to_lowercase().contains("notepad"));
        // They are complete whenever five minutes are over.
        let seen = eventually(330, has_it).await;
        ensure!(seen, "{:?}, but {:?}", handle.usage_state(&self.pc), read());
        Ok(format!("{} of them", read().len()))
    }

    async fn lock(&mut self) -> anyhow::Result<String> {
        let lock = Power { action: PowerAction::Lock, seconds: 0, force: false };
        self.ask(Command::Run(RunCommand::Power(lock))).await?;
        let pc = self.pc;
        let time = self
            .teacher
            .until("the PC says that it is locked", |t, _| {
                t.statuses.get(&pc).is_some_and(|status| status.screen == ScreenState::Protected)
            })
            .await?;
        let picture = self.picture("8-locked").await;
        ensure!(picture.is_err(), "there is a picture of the screen for signing in");
        Ok(format!("after {time:.0?}"))
    }

    async fn command_line(&mut self) -> anyhow::Result<String> {
        let (id, shell) = (TERMINAL, Shell::CommandPrompt);
        let open = TerminalCommand::Open { id, shell, size: TerminalSize::new(100, 30) };
        self.ask(Command::Terminal(open)).await?;
        let keys = "echo %USERNAME%_%OS%_works\r".to_owned();
        self.ask(Command::Terminal(TerminalCommand::Type { id, keys })).await?;
        let (handle, pc, mut seen) = (self.teacher.handle.clone(), self.pc, Vec::new());
        let has = |seen: &[u8]| {
            let text = String::from_utf8_lossy(seen);
            // What stands around it moves the cursor.
            let mut words = text.split(|letter: char| letter.is_whitespace() || letter == '\x1b');
            words.rfind(|word| word.ends_with("_NT_works")).map(str::to_owned)
        };
        let said = self.teacher.until("the command line answers", |_, event| {
            if let Some(ConsoleEvent::Terminal {
                event: TerminalEvent::Output { piece, .. }, ..
            }) = event
            {
                seen.extend_from_slice(piece);
                handle.send(&pc, &Command::Terminal(TerminalCommand::Seen { id, pieces: 1 }));
            }
            has(&seen).is_some()
        });
        let took = said.await;
        self.ask(Command::Terminal(TerminalCommand::Close(id))).await?;
        let took = took.with_context(|| String::from_utf8_lossy(&seen).into_owned())?;
        Ok(format!("{} after {took:.0?}", has(&seen).unwrap_or_default()))
    }

    async fn files(&self) -> anyhow::Result<String> {
        let (handle, pc, name) = (&self.teacher.handle, self.pc, "Roomwright test.txt");
        let (content, item) = ("Work ".repeat(100_000), self.folder.join(name));
        fs::write(&item, &content)?;
        let place = Location { folder: Folder::Documents, below: "Roomwright test".into() };
        let (to, items) = (place.clone(), vec![item]);
        let wanted = HandOut { items, to, if_there: IfThere::Replace, then: Afterwards::Nothing };
        let there = moved(handle.clone(), handle.hand_out(wanted, &[pc])).await?;

        let mut files = Vec::new();
        let found = |new| files.extend(new);
        let user =
            handle.find_files(&pc, place.clone(), vec![name.into()], false, found).await?.user;
        ensure!(files.len() == 1, "{} files were found", files.len());
        let into = self.folder.join("collected");
        let pickup = Pickup { pc, label: "Student".into(), user: user.clone(), files };
        let wanted = Collection {
            from: place.clone(),
            pickups: vec![pickup],
            into: into.clone(),
            sorting: Sorting::Together,
        };
        let back = moved(handle.clone(), handle.collect(wanted)).await?;
        let copy = fs::read_dir(&into)?.next().context("nothing came back")??.path();
        ensure!(fs::read_to_string(&copy)? == content, "{copy:?} is damaged");

        let (gone, problems) = handle.delete_files(&pc, &user, place, &[name.into()]).await?;
        ensure!(gone == 1, "it could not be deleted: {problems:?}");
        Ok(format!("there after {there:.0?}, back after {back:.0?}"))
    }

    async fn record(&mut self) -> anyhow::Result<String> {
        let handle = self.teacher.handle.clone();
        handle.set_recording(RecordingSettings { interval_ms: 1000, ..Default::default() })?;
        handle.record(&[self.pc], true);
        tokio::time::sleep(Duration::from_secs(4)).await;
        let picture = self.picture("5-recording").await;
        handle.record(&[self.pc], false);
        let done = || handle.recordings().is_ok_and(|all| all.iter().any(|one| !one.is_running));
        ensure!(eventually(10, done).await, "there is no recording");
        picture?;
        let recorded = handle.recordings()?.remove(0).entry;
        let length = recorded.length.context("nobody finished it")?;
        ensure!(length > 2000, "it is only {length} ms long");
        let end = recorded.path.extension().context("no kind of file")?.to_owned();
        fs::copy(&recorded.path, self.pictures.join("5-recording").with_extension(end))?;
        Ok(format!("{length} ms, {} KB", recorded.bytes / 1024))
    }

    async fn report(&self) -> anyhow::Result<String> {
        let Reply::System(report) = self.ask(Command::System).await? else {
            bail!("no report came")
        };
        ensure!(!report.programs.is_empty(), "no programs are installed");
        ensure!(!report.connections.is_empty(), "there is no network");
        ensure!(report.people.is_some(), "an administrator should see accounts");
        ensure!(report.unread.is_empty(), "Windows didn't tell {:?}", report.unread);
        Ok(format!(
            "{:?}, {:?}, {} programs",
            report.computer,
            report.windows,
            report.programs.len()
        ))
    }

    fn equipment(&self) -> anyhow::Result<String> {
        let known = self.teacher.handle.equipment(&self.pc).context("nothing is known")?;
        let parts: Vec<_> = known.state.parts.iter().map(|listed| &listed.part).collect();
        ensure!(!parts.is_empty(), "it has no parts");
        let names: Vec<_> =
            parts.iter().map(|part| format!("{}: {}", part.kind.label(), part.name)).collect();
        Ok(names.join(", "))
    }

    /// Many PCs in data centres have no loudspeakers. Then it has to say so.
    async fn sound(&self) -> anyhow::Result<String> {
        match self.ask(Command::Run(RunCommand::Volume(30))).await {
            Ok(_) => Ok("30%".into()),
            Err(problem) => Ok(format!("refused, because {problem}")),
        }
    }

    async fn countdown(&mut self) -> anyhow::Result<String> {
        let before = self.picture("6-before").await?;
        let lock = Power { action: PowerAction::Lock, seconds: 60, force: false };
        self.ask(Command::Run(RunCommand::Power(lock))).await?;
        let is = |event: Option<&ConsoleEvent>, wanted: fn(&PowerState) -> bool| matches!(event, Some(ConsoleEvent::Power { state, .. }) if wanted(state));
        let began = self
            .teacher
            .until("it counts down", |_, event| {
                is(event, |state| matches!(state, PowerState::Leaving { .. }))
            })
            .await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let seen = self.has_changed("6-countdown", &before).await;
        self.ask(Command::Run(RunCommand::StayOn)).await?;
        began?;
        self.teacher
            .until("it is called off", |_, event| {
                is(event, |state| matches!(state, PowerState::Staying))
            })
            .await?;
        seen
    }

    async fn use_rules(&mut self, set: RuleSet) -> anyhow::Result<()> {
        let (handle, pc) = (self.teacher.handle.clone(), self.pc);
        let set = handle.save_rules(set)?;
        // In case that something goes wrong here: this PC needs its network.
        let until = jiff::Timestamp::now().as_second() + 300;
        handle.order_rules(&pc, RulesOrder::Use { set, until: Some(until) }).await?;
        let on =
            || handle.rules(&pc).rules.is_some_and(|rules| rules.on && rules.version.id == set);
        ensure!(eventually(20, on).await, "they don't apply: {:?}", handle.rules(&pc));
        let problems = handle.rules(&pc).problems;
        ensure!(problems.is_empty(), "{problems:?}");
        Ok(())
    }

    async fn rules(&mut self) -> anyhow::Result<String> {
        let reached = internet()?;
        self.use_rules(strict("Exam", true)?).await?;
        let changed = differences(&self.usual, &settled().await);
        println!("      {}", changed.join("\n      "));
        ensure!(changed.len() >= 5, "Windows knows nothing about them");
        if let Ok(time) = internet() {
            bail!("the internet can still be reached after {time:.0?}, and {reached:.0?} before");
        }
        let launch = Launch { what: "notepad.exe".into(), arguments: String::new() };
        let opened = self.ask(Command::Run(RunCommand::Open(launch))).await;
        let told = self
            .teacher
            .until("the blocked program is noticed", |_, event| {
                matches!(event, Some(ConsoleEvent::Blocked { what: Blocked::Program(_), .. }))
            })
            .await
            .with_context(|| format!("opening it: {opened:?}"))?;
        self.picture("7-rules").await?;
        self.runs("notepad.exe", false).await?;
        Ok(format!("{} policies, the program was noticed after {told:.0?}", changed.len()))
    }

    async fn no_rules(&mut self) -> anyhow::Result<String> {
        self.teacher.handle.order_rules(&self.pc, RulesOrder::TakeAway).await?;
        let (handle, pc) = (self.teacher.handle.clone(), self.pc);
        let gone = || handle.rules(&pc).rules.is_none() && policies() == self.usual;
        if !eventually(20, gone).await {
            same(&self.usual, &policies())?;
            bail!("the PC still has rules: {:?}", handle.rules(&pc));
        }
        let time = internet()?;
        self.open("notepad.exe").await?;
        self.close("notepad.exe").await?;
        Ok(format!("everything is as before, and the internet is back after {time:.0?}"))
    }

    /// Ends the service without warning while rules apply. They stay for the uninstaller.
    async fn rules_after_a_crash(&mut self) -> anyhow::Result<String> {
        let mut rules = strict("Quiet", false)?;
        rules.screen.no_lock = false;
        self.use_rules(rules).await?;
        let while_on = settled().await;
        ensure!(while_on != self.usual, "Windows knows nothing about them");
        output("taskkill", &["/f", "/im", "roomwright-student.exe"])?;
        let since = Instant::now();
        self.teacher.until("the PC is missed", |t, _| t.online().is_empty()).await?;
        self.teacher.until("it is back", |t, _| !t.online().is_empty()).await?;
        let time = since.elapsed();
        let (handle, pc) = (self.teacher.handle.clone(), self.pc);
        let on = || handle.rules(&pc).rules.is_some_and(|rules| rules.on);
        ensure!(eventually(20, on).await, "they are gone: {:?}", handle.rules(&pc));
        ensure!(eventually(20, || policies() == while_on).await, "Windows forgot them");
        Ok(format!("the PC was back after {time:.1?}"))
    }
}

/// Everything that Windows can be asked for.
fn strict(name: &str, block_internet: bool) -> anyhow::Result<RuleSet> {
    Ok(RuleSet {
        name: name.into(),
        block_internet,
        apps: AppPolicy {
            mode: ListMode::BlockListed,
            patterns: vec![AppPattern::parse("notepad.exe")?],
        },
        sites: SitePolicy {
            mode: ListMode::BlockListed,
            patterns: vec![SitePattern::parse(BLOCKED)?],
            ..SitePolicy::default()
        },
        devices: DeviceRules {
            block_usb_storage: true,
            block_optical: true,
            block_printing: true,
            block_task_manager: true,
        },
        screen: ScreenRules {
            no_lock: true,
            no_password_change: true,
            no_sign_out: true,
            no_switch_user: true,
        },
        ..RuleSet::default()
    })
}

/// How much of a picture has its most common colour, in percent. Nearly the same colours
/// count as one.
fn plain(picture: &Frame) -> f64 {
    let mut colours: HashMap<[u8; 3], usize> = HashMap::new();
    for pixel in picture.pixels.chunks_exact(4) {
        *colours.entry([pixel[0] >> 4, pixel[1] >> 4, pixel[2] >> 4]).or_default() += 1;
    }
    let most = colours.into_values().max().unwrap_or_default();
    most as f64 * 400.0 / picture.pixels.len().max(1) as f64
}

/// How many pixels look different, in percent.
fn changed(before: &Frame, after: &Frame) -> f64 {
    let is_new = |(old, new): &(&[u8], &[u8])| {
        old.iter().zip(*new).any(|(old, new)| old.abs_diff(*new) > 24)
    };
    let pairs = before.pixels.chunks_exact(4).zip(after.pixels.chunks_exact(4));
    pairs.filter(is_new).count() as f64 * 400.0 / after.pixels.len().max(1) as f64
}

fn output(program: &str, arguments: &[&str]) -> anyhow::Result<String> {
    let output = Process::new(program).args(arguments).output()?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// What is in the registry about what is allowed, and whether PCs can print.
fn policies() -> String {
    let mut all = String::new();
    for place in POLICIES {
        all += &output("reg", &["query", place, "/s"]).unwrap_or_default();
    }
    let spooler = output("sc", &["query", "Spooler"]).unwrap_or_default();
    let state = spooler.lines().find(|line| line.contains("STATE")).unwrap_or("no spooler");
    all + "Spooler" + state
}

/// The same once nothing changes any more. The PC changes Windows on the side.
async fn settled() -> String {
    let mut last = policies();
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let now = policies();
        if now == last {
            return now;
        }
        last = now;
    }
}

/// The lines that only one of them has, below the place they belong to.
fn differences(before: &str, after: &str) -> Vec<String> {
    let lines = |text: &str| -> Vec<String> {
        let mut place = String::new();
        let mut all = Vec::new();
        for line in text.lines().map(str::trim_end).filter(|line| !line.is_empty()) {
            if line.starts_with("HKEY") {
                place = line.to_owned();
                all.push(place.clone());
            } else {
                all.push(format!("{place}: {}", line.trim()));
            }
        }
        all
    };
    let (before, after) = (lines(before), lines(after));
    let (old, new): (HashSet<_>, HashSet<_>) = (before.iter().collect(), after.iter().collect());
    let gone = before.iter().filter(|line| !new.contains(line)).map(|line| format!("- {line}"));
    let come = after.iter().filter(|line| !old.contains(line)).map(|line| format!("+ {line}"));
    gone.chain(come).collect()
}

fn same(before: &str, after: &str) -> anyhow::Result<String> {
    let differences = differences(before, after);
    ensure!(differences.is_empty(), "\n      {}", differences.join("\n      "));
    Ok(String::new())
}

/// How long it takes to reach somebody outside, by an address that needs no name server.
fn internet() -> anyhow::Result<Duration> {
    let since = Instant::now();
    TcpStream::connect_timeout(&SocketAddr::from(([1, 1, 1, 1], 443)), Duration::from_secs(5))?;
    Ok(since.elapsed())
}

async fn eventually(seconds: u64, check: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(seconds);
    while !check() {
        if Instant::now() > end {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    true
}

/// The browsers of this PC, and a website on it that says who asked for what.
struct Browsers {
    programs: Vec<PathBuf>,
    address: SocketAddr,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Browsers {
    fn find() -> anyhow::Result<Self> {
        let folders: Vec<_> =
            ["ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(std::env::var_os).collect();
        let mut programs = Vec::new();
        for place in [
            r"Microsoft\Edge\Application\msedge.exe",
            r"Google\Chrome\Application\chrome.exe",
            r"Mozilla Firefox\firefox.exe",
        ] {
            let mut paths = folders.iter().map(|folder| Path::new(folder).join(place));
            programs.extend(paths.find(|path| path.is_file()));
        }
        ensure!(!programs.is_empty(), "there are none here");
        let website = TcpListener::bind(("127.0.0.1", 0))?;
        let address = website.local_addr()?;
        let asked = Arc::new(Mutex::new(Vec::new()));
        let list = Arc::clone(&asked);
        std::thread::spawn(move || {
            for visitor in website.incoming().flatten() {
                let list = Arc::clone(&list);
                // Browsers keep some connections open without asking for anything.
                std::thread::spawn(move || {
                    let mut lines = BufReader::new(&visitor).lines().map_while(Result::ok);
                    let host = lines.find_map(|line| Some(line.strip_prefix("Host: ")?.to_owned()));
                    lines.find(String::is_empty);
                    list.lock().unwrap_or_else(PoisonError::into_inner).extend(host);
                    let page = "<title>A page</title><p>Hello";
                    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close";
                    let _ =
                        write!(&visitor, "{head}\r\nContent-Length: {}\r\n\r\n{page}", page.len());
                });
            }
        });
        Ok(Self { programs, address, asked })
    }

    /// Opens a page of both websites in each browser, and looks who gets there.
    fn open_pages(&self, both: bool) -> anyhow::Result<String> {
        let mut names = Vec::new();
        for program in &self.programs {
            let name = program.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            for (site, wanted) in [(ALLOWED, true), (BLOCKED, both)] {
                let mut came = self.open(program, site)?;
                // The very first start of a browser can take longer than a page may.
                for _ in 0..2 {
                    if wanted && !came {
                        came = self.open(program, site)?;
                    }
                }
                ensure!(came == wanted, "{name} reached {site}: {came}");
            }
            names.push(name);
        }
        Ok(names.join(", "))
    }

    /// Whether the browser asks for the page.
    fn open(&self, program: &Path, site: &str) -> anyhow::Result<bool> {
        self.forget();
        let profile = TempDir::new()?;
        let page = format!("http://{site}:{}/", self.address.port());
        let mut browser = Process::new(program);
        if program.ends_with("firefox.exe") {
            let picture = profile.path().join("page.png");
            browser.arg("-headless").arg("-profile").arg(profile.path());
            browser.arg("-screenshot").arg(picture).arg(&page);
        } else {
            let folder = format!("--user-data-dir={}", profile.path().display());
            browser.args(["--headless=new", "--no-first-run", "--disable-gpu", "--dump-dom"]);
            browser.arg(folder).arg(&page);
        }
        let mut browser = browser.stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        let end = Instant::now() + Duration::from_secs(20);
        while browser.try_wait()?.is_none() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = output("taskkill", &["/f", "/t", "/pid", &browser.id().to_string()]);
        let _ = browser.wait();
        Ok(self.was_asked_for(site))
    }

    fn forget(&self) {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    fn was_asked_for(&self, site: &str) -> bool {
        let asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.iter().any(|host| host.starts_with(site))
    }
}
