//! A made-up student PC, for tests and for practising without a classroom. It
//! never looks at the real screen.

use std::{
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering},
    },
    time::Duration,
};

use jiff::{SignedDuration, Timestamp};
use rw_media::{
    CaptureError, Frame, ScreenSource, TestPattern,
    camera::{Camera, CameraError, MadeUpCamera},
    voice::{Listener, Microphone, Moment, SoundError, Speaker, Tone, pitch},
};
use rw_policy::apps::TrustedDirs;
use rw_proto::{
    HardwareAddress, InputEvent, KeyStep, MediaPacket, MediaPayload, MonitorChoice, Part,
    PowerAction, Reply, RunCommand, RunningProgram, Shell, StreamId, StudentStatus, SystemReport,
    TerminalSize,
};

use crate::{
    AskAgain, Cameras, CommandLine, Disk, InFront, InUse, Inventory, Machine, MachineRules, News,
    OpenPage, OpenProgram, Platform, Player, ProcessCost, Scene, ShellSetting, Showing,
    SimulatedDisk, SimulatedShell, Sounds, Watching, caretaker, made_up_parts, made_up_report,
    simulated_report::card,
};

/// How many of the last scenes it remembers.
const MEMORY: usize = 50;

/// Its browser has window number 1.
const FIRST_WINDOW: u64 = 2;

/// What would have reached the PC's keyboard and mouse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pressed {
    Input(InputEvent, MonitorChoice),
    Keys(Vec<KeyStep>),
}

/// One copy of a program that is running.
#[derive(Clone)]
struct Copy {
    process: u32,
    started: Timestamp,
    program: RunningProgram,
}

pub struct SimulatedPc {
    seed: u32,
    size: (u32, u32),
    /// `None` if nothing ever moves on its screen.
    pace: Option<Duration>,
    status: Mutex<StudentStatus>,
    scene: Mutex<Scene>,
    /// What it has shown, oldest first.
    shown: Mutex<Vec<Scene>>,
    locked: AtomicBool,
    pressed: Mutex<Vec<Pressed>>,
    clipboard: Mutex<String>,
    /// Starts with the first shared screen.
    player: OnceLock<Option<Player>>,
    shared: Arc<Mutex<Option<(StreamId, Frame)>>>,
    played_video: AtomicBool,
    programs: Mutex<Vec<Copy>>,
    next_process: AtomicU32,
    /// The tabs of its only browser window. The last one is in front.
    tabs: Mutex<Vec<OpenPage>>,
    is_private: AtomicBool,
    front: Mutex<InFront>,
    enforced: Mutex<MachineRules>,
    parts: Mutex<Vec<Part>>,
    /// How far its clock is ahead.
    ahead: Mutex<Duration>,
    /// What was done here once, oldest first, and what the student was told of it.
    ran: Mutex<Vec<RunCommand>>,
    news: Mutex<Vec<News>>,
    loudest: Mutex<Option<u8>>,
    went: Mutex<Vec<(PowerAction, bool)>>,
    disk: Arc<SimulatedDisk>,
    shells: Mutex<Vec<Arc<SimulatedShell>>>,
    /// How high the voice is that comes out of its loudspeakers right now, in hertz.
    heard: Arc<Mutex<Option<u32>>>,
    /// How high the student's own voice is. `None` if there is no microphone.
    voice: Mutex<Option<u32>>,
    is_listened_to: Arc<AtomicBool>,
    /// Which test pattern its camera shows. `None` if it has none.
    camera: Mutex<Option<u32>>,
    is_seen: Arc<AtomicBool>,
    /// The last picture of themselves that the student was shown.
    own_picture: Mutex<Option<Frame>>,
    volume: Arc<AtomicU8>,
    /// Why this PC can't do what it is asked.
    trouble: Mutex<Option<String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SimulatedPc {
    /// PCs with different seeds show different pictures.
    pub fn new(seed: u32) -> Self {
        let programs = [
            program("Writer", "writer.exe", "Where rain comes from - Writer", 182_000),
            program("Star Hopper", "starhopper.exe", "Star Hopper", 411_000),
            program("Clipboard helper", "cliphelp.exe", "", 9_000),
            RunningProgram {
                essential: true,
                ..program("Windows Explorer", "explorer.exe", "", 96_000)
            },
        ];
        // They have been open for a while.
        let started = Timestamp::now() - SignedDuration::from_mins(10);
        let copies =
            (1..).zip(programs).map(|(process, program)| Copy { process, started, program });
        Self {
            seed,
            size: (1280, 720),
            pace: Some(Duration::from_millis(50)),
            status: Mutex::new(StudentStatus {
                user: Some(format!("student{seed}")),
                ..StudentStatus::default()
            }),
            scene: Mutex::default(),
            shown: Mutex::default(),
            locked: AtomicBool::default(),
            pressed: Mutex::default(),
            clipboard: Mutex::default(),
            player: OnceLock::new(),
            shared: Arc::default(),
            played_video: AtomicBool::default(),
            programs: Mutex::new(copies.collect()),
            next_process: AtomicU32::new(100),
            tabs: Mutex::default(),
            is_private: AtomicBool::default(),
            front: Mutex::new(in_front(FIRST_WINDOW, "Writer", "writer.exe")),
            enforced: Mutex::default(),
            parts: Mutex::new(made_up_parts(seed)),
            ahead: Mutex::default(),
            ran: Mutex::default(),
            news: Mutex::default(),
            loudest: Mutex::default(),
            went: Mutex::default(),
            disk: Arc::new(SimulatedDisk::new()),
            shells: Mutex::default(),
            heard: Arc::default(),
            voice: Mutex::new(Some(300)),
            is_listened_to: Arc::default(),
            camera: Mutex::new(Some(seed + 1000)),
            is_seen: Arc::default(),
            own_picture: Mutex::default(),
            volume: Arc::new(AtomicU8::new(40)),
            trouble: Mutex::default(),
        }
    }

    /// A PC on whose screen nothing moves.
    pub fn still(seed: u32) -> Self {
        Self { pace: None, ..Self::new(seed) }
    }

    /// The same PC with a screen of another size, on which something moves as smoothly as
    /// most monitors show it.
    pub fn with_screen(self, width: u32, height: u32) -> Self {
        Self { size: (width, height), pace: Some(Duration::from_millis(16)), ..self }
    }

    pub fn change_status(&self, change: impl FnOnce(&mut StudentStatus)) {
        change(&mut lock(&self.status));
    }

    /// What the student is being told right now about who can see their screen.
    pub fn watching(&self) -> Watching {
        lock(&self.scene).watching.clone()
    }

    /// Everything the student is being shown right now.
    pub fn scene(&self) -> Scene {
        lock(&self.scene).clone()
    }

    /// Whether the student was shown something like this since `forget_shown`, even
    /// if only for a moment. A connection can be back so soon that looking at
    /// `scene` now and then misses what was there in between.
    pub fn has_shown(&self, check: impl Fn(&Scene) -> bool) -> bool {
        lock(&self.shown).iter().any(check)
    }

    pub fn forget_shown(&self) {
        lock(&self.shown).clear();
    }

    /// The picture of a shared screen that the student sees. `None` before the
    /// first one, and while that screen can't be shown.
    pub fn shared_picture(&self) -> Option<Frame> {
        let wanted = lock(&self.scene).shared.as_ref()?.options.stream;
        // One that comes out of the player late belongs to an earlier share.
        lock(&self.shared).clone().filter(|(stream, _)| *stream == wanted).map(|(_, frame)| frame)
    }

    /// Whether part of a shared screen came as video.
    pub fn has_played_video(&self) -> bool {
        self.played_video.load(Ordering::Relaxed)
    }

    pub fn is_locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed)
    }

    /// What the teacher typed and clicked so far.
    pub fn pressed(&self) -> Vec<Pressed> {
        lock(&self.pressed).clone()
    }

    /// What was done here once, such as opening a website.
    pub fn ran(&self) -> Vec<RunCommand> {
        lock(&self.ran).clone()
    }

    pub fn news(&self) -> Vec<News> {
        lock(&self.news).clone()
    }

    pub fn loudest(&self) -> Option<u8> {
        *lock(&self.loudest)
    }

    /// How this PC was switched off, or the student signed out, and whether it was
    /// forced. It stays there all the same.
    pub fn went(&self) -> Vec<(PowerAction, bool)> {
        lock(&self.went).clone()
    }

    /// The student's files.
    pub fn files(&self) -> &SimulatedDisk {
        &self.disk
    }

    /// The student opens a program.
    pub fn open_program(&self, name: &str, file: &str) {
        let process = self.next_process.fetch_add(1, Ordering::Relaxed);
        let program = program(name, file, name, 100_000);
        lock(&self.programs).push(Copy { process, started: Timestamp::now(), program });
        *lock(&self.front) = in_front(FIRST_WINDOW + u64::from(process), name, file);
    }

    /// The student opens a page in another tab of the browser.
    pub fn open_page(&self, address: &str, title: &str) {
        let (address, title) = (Some(address.into()), title.into());
        lock(&self.tabs).push(OpenPage { window: 1, address, title });
        *lock(&self.front) = in_front(1, "Browser", "browser.exe");
    }

    /// Whether its browser window is a private one.
    pub fn make_private(&self, private: bool) {
        self.is_private.store(private, Ordering::Relaxed);
    }

    /// What the rules have changed about this PC.
    pub fn enforced(&self) -> MachineRules {
        lock(&self.enforced).clone()
    }

    /// Somebody takes these parts away.
    pub fn take_away(&self, which: impl Fn(&Part) -> bool) -> Vec<Part> {
        lock(&self.parts).extract_if(.., |part| which(part)).collect()
    }

    pub fn plug_in(&self, part: Part) {
        lock(&self.parts).push(part);
    }

    /// Puts all its clocks forward, as if this much time had passed.
    pub fn let_pass(&self, time: Duration) {
        *lock(&self.ahead) += time;
    }

    /// How many command lines are open.
    pub fn open_shells(&self) -> usize {
        lock(&self.shells).iter().filter(|shell| !shell.has_ended()).count()
    }

    /// How high the voice is that can be heard here right now, in hertz.
    pub fn heard(&self) -> Option<u32> {
        *lock(&self.heard)
    }

    /// Plugs in a camera that shows this test pattern, or takes it away. One that is open
    /// already stays as it is.
    pub fn set_camera(&self, pattern: Option<u32>) {
        *lock(&self.camera) = pattern;
    }

    /// Whether its camera is on.
    pub fn is_seen(&self) -> bool {
        self.is_seen.load(Ordering::Relaxed)
    }

    /// The last picture of themselves that the student was shown.
    pub fn own_picture(&self) -> Option<Frame> {
        lock(&self.own_picture).clone()
    }

    /// Gives the student a voice of this height, or takes the microphone away.
    pub fn set_voice(&self, hertz: Option<u32>) {
        *lock(&self.voice) = hertz;
    }

    /// Whether the microphone is in use.
    pub fn is_listened_to(&self) -> bool {
        self.is_listened_to.load(Ordering::Relaxed)
    }

    /// How loud the student has the sound, in percent.
    pub fn set_volume(&self, percent: u8) {
        self.volume.store(percent, Ordering::Relaxed);
    }

    /// From now on nothing works here, for this reason. `None` ends that.
    pub fn break_down(&self, reason: Option<&str>) {
        *lock(&self.trouble) = reason.map(str::to_owned);
        *lock(&self.disk.trouble) = reason.map(str::to_owned);
    }

    fn check(&self) -> Result<(), String> {
        lock(&self.trouble).clone().map_or(Ok(()), Err)
    }

    /// Writer asks whether to save, unless it is forced.
    fn close(&self, file: &str, force: bool) -> Result<Reply, String> {
        let mut programs = lock(&self.programs);
        let position = programs.iter().position(|copy| copy.program.file == file);
        let Some(position) = position else {
            return Err(format!("{file} isn't running here"));
        };
        let RunningProgram { name, essential, .. } = programs[position].program.clone();
        if essential {
            return Err(format!("{name} belongs to Windows and can't be closed"));
        }
        let asks = file == "writer.exe" && !force;
        if !asks {
            programs.remove(position);
        }
        Ok(Reply::Closed { name, left: u32::from(asks) })
    }

    fn running(&self) -> Vec<RunningProgram> {
        lock(&self.programs).iter().map(|copy| copy.program.clone()).collect()
    }
}

fn in_front(window: u64, name: &str, file: &str) -> InFront {
    InFront { window, name: name.into(), file: file.into() }
}

fn program(name: &str, file: &str, window: &str, memory_kb: u64) -> RunningProgram {
    RunningProgram {
        name: name.into(),
        file: file.into(),
        windows: (!window.is_empty()).then(|| window.into()).into_iter().collect(),
        memory_kb,
        essential: false,
    }
}

impl Platform for SimulatedPc {
    fn open_screen(&self) -> Result<Box<dyn ScreenSource>, CaptureError> {
        let (width, height) = self.size;
        let screen = TestPattern::new(self.seed, width, height);
        Ok(Box::new(match self.pace {
            Some(pace) => screen.with_interval(pace),
            None => screen.paused(),
        }))
    }

    fn status(&self) -> StudentStatus {
        lock(&self.status).clone()
    }

    fn show(&self, scene: &Scene) {
        *lock(&self.scene) = scene.clone();
        let mut shown = lock(&self.shown);
        if shown.len() == MEMORY {
            shown.remove(0);
        }
        shown.push(scene.clone());
    }

    fn show_shared(&self, packet: MediaPacket, again: &AskAgain) {
        let player = self.player.get_or_init(|| {
            let shared = Arc::clone(&self.shared);
            let show = move |stream, showing: Showing<'_>| {
                *lock(&shared) = match showing {
                    Showing::Picture(frame) => Some((stream, frame.clone())),
                    Showing::Paused(_) => None,
                };
            };
            Player::start(show).ok()
        });
        if matches!(packet.payload, MediaPayload::H264 { .. }) {
            self.played_video.store(true, Ordering::Relaxed);
        }
        if let Some(player) = player {
            player.play(packet, again.clone());
        }
    }

    fn lock_input(&self, locked: bool) -> Result<(), String> {
        self.locked.store(locked, Ordering::Relaxed);
        Ok(())
    }

    fn input(&self, event: InputEvent, monitor: MonitorChoice) {
        lock(&self.pressed).push(Pressed::Input(event, monitor));
    }

    fn press_keys(&self, steps: &[KeyStep]) -> Result<(), String> {
        lock(&self.pressed).push(Pressed::Keys(steps.to_vec()));
        Ok(())
    }

    fn clipboard(&self) -> Result<String, String> {
        Ok(lock(&self.clipboard).clone())
    }

    fn set_clipboard(&self, text: &str) -> Result<(), String> {
        text.clone_into(&mut lock(&self.clipboard));
        Ok(())
    }

    fn run(&self, command: &RunCommand) -> Result<Reply, String> {
        self.check()?;
        lock(&self.ran).push(command.clone());
        match command {
            RunCommand::Programs => Ok(Reply::Programs(self.running())),
            RunCommand::Close { file, force } => self.close(file, *force),
            RunCommand::Power(power) => {
                lock(&self.went).push((power.action, power.force));
                Ok(Reply::Done)
            }
            _ => Ok(Reply::Done),
        }
    }

    fn limit_volume(&self, loudest: Option<u8>) {
        *lock(&self.loudest) = loudest;
    }

    fn tell(&self, news: &News) {
        lock(&self.news).push(news.clone());
    }

    fn disk(&self) -> Arc<dyn Disk> {
        Arc::clone(&self.disk) as Arc<dyn Disk>
    }

    fn open_shell(
        &self,
        shell: Shell,
        _size: TerminalSize,
    ) -> Result<Arc<dyn CommandLine>, String> {
        self.check()?;
        let programs = self.running();
        let setting = ShellSetting {
            user: lock(&self.status).user.clone().unwrap_or_default(),
            pc: format!("PC-{:02}", self.seed),
            home: self.disk.home().into(),
            programs: Box::new(move || programs.clone()),
        };
        let shell = Arc::new(SimulatedShell::open(setting, shell));
        lock(&self.shells).push(Arc::clone(&shell));
        Ok(shell)
    }
}

/// Notes for how long a microphone is in use.
struct Used(Tone, Arc<AtomicBool>);

impl Microphone for Used {
    fn listen(&mut self) -> Result<Moment, SoundError> {
        self.0.listen()
    }
}

impl Drop for Used {
    fn drop(&mut self) {
        self.1.store(false, Ordering::Relaxed);
    }
}

/// The same for loudspeakers.
struct Heard(Arc<Mutex<Option<u32>>>);

impl Heard {
    fn note(&self, moment: &Moment) {
        *lock(&self.0) = pitch(moment);
    }
}

impl Drop for Heard {
    fn drop(&mut self) {
        *lock(&self.0) = None;
    }
}

impl Sounds for SimulatedPc {
    fn open_speaker(&self) -> Result<Box<dyn Speaker>, SoundError> {
        let heard = Heard(Arc::clone(&self.heard));
        let volume = Arc::clone(&self.volume);
        let volume = move || volume.load(Ordering::Relaxed);
        Ok(Box::new(Listener::new(volume, move |moment| heard.note(moment))))
    }

    fn open_microphone(&self) -> Result<Box<dyn Microphone>, SoundError> {
        let voice = lock(&self.voice).ok_or(SoundError::NoMicrophone)?;
        self.is_listened_to.store(true, Ordering::Relaxed);
        Ok(Box::new(Used(Tone::new(voice), Arc::clone(&self.is_listened_to))))
    }
}

/// Its camera is on for as long as this lives.
struct Seen(MadeUpCamera, Arc<AtomicBool>);

impl Camera for Seen {
    fn picture(&mut self) -> Result<Frame, CameraError> {
        self.0.picture()
    }
}

impl Drop for Seen {
    fn drop(&mut self) {
        self.1.store(false, Ordering::Relaxed);
    }
}

impl Cameras for SimulatedPc {
    fn has_camera(&self) -> bool {
        lock(&self.camera).is_some()
    }

    fn open_camera(&self) -> Result<Box<dyn Camera>, CameraError> {
        let pattern = lock(&self.camera).ok_or(CameraError::Gone)?;
        self.is_seen.store(true, Ordering::Relaxed);
        Ok(Box::new(Seen(MadeUpCamera::new(pattern), Arc::clone(&self.is_seen))))
    }

    fn show_camera(&self, picture: &Frame) {
        *lock(&self.own_picture) = Some(picture.clone());
    }
}

impl InUse for SimulatedPc {
    fn programs(&self) -> Vec<OpenProgram> {
        let programs = lock(&self.programs);
        let open = programs.iter().filter(|copy| !copy.program.windows.is_empty());
        open.map(|Copy { process, started, program }| OpenProgram {
            process: *process,
            started: *started,
            name: program.name.clone(),
            file: program.file.clone(),
            path: Some(format!(r"C:\Program Files\{}\{}", program.name, program.file)),
            product: Some(program.name.clone()),
        })
        .collect()
    }

    fn end(&self, process: u32, force: bool) -> Result<(), String> {
        self.check()?;
        let mut programs = lock(&self.programs);
        programs.retain(|copy| {
            let asks = copy.program.file == "writer.exe" && !force;
            copy.process != process || asks
        });
        Ok(())
    }

    fn pages(&self) -> Vec<OpenPage> {
        lock(&self.tabs).last().cloned().into_iter().collect()
    }

    fn page_to_note(&self, window: u64) -> Option<OpenPage> {
        let may = !self.is_private.load(Ordering::Relaxed);
        self.pages().into_iter().find(|page| may && page.window == window)
    }

    fn leave(&self, page: &OpenPage, instead: Option<&str>) -> Result<(), String> {
        self.check()?;
        let mut tabs = lock(&self.tabs);
        if tabs.last() == Some(page) {
            tabs.pop();
            tabs.extend(instead.map(|address| OpenPage {
                address: Some(address.into()),
                title: address.into(),
                ..page.clone()
            }));
        }
        Ok(())
    }

    fn in_front(&self) -> Option<InFront> {
        Some(lock(&self.front).clone())
    }

    fn trusted(&self) -> TrustedDirs {
        TrustedDirs::new(r"C:\Windows", r"C:\Program Files\Roomwright").expect("both are folders")
    }
}

impl Machine for SimulatedPc {
    fn can(&self, action: PowerAction) -> Result<(), String> {
        match action {
            PowerAction::Hibernate => Err("this PC can't hibernate".into()),
            _ => Ok(()),
        }
    }

    fn power(&self, action: PowerAction, force: bool) -> Result<(), String> {
        self.check()?;
        lock(&self.went).push((action, force));
        Ok(())
    }

    fn cards(&self) -> Vec<HardwareAddress> {
        vec![card(self.seed)]
    }

    fn enforce(&self, rules: &MachineRules) -> Vec<String> {
        lock(&self.enforced).clone_from(rules);
        self.check().err().into_iter().collect()
    }

    /// Each of them keeps one core busy for a tenth of the time.
    fn processes(&self) -> Vec<ProcessCost> {
        let ahead = *lock(&self.ahead);
        let programs = lock(&self.programs);
        let cost = |Copy { process, started, program }: &Copy| ProcessCost {
            process: *process,
            started: *started,
            name: program.name.clone(),
            file: program.file.clone(),
            processor: ahead / 10,
            memory: program.memory_kb * 1024,
        };
        programs.iter().map(cost).collect()
    }

    fn equipment(&self) -> Inventory {
        Inventory { parts: lock(&self.parts).clone(), unread: Vec::new() }
    }

    fn report(&self) -> SystemReport {
        let user = lock(&self.status).user.clone();
        let name = format!("PC{}", self.seed);
        made_up_report(self.seed, &name, user.as_deref(), &lock(&self.parts))
    }

    fn clock(&self) -> (Timestamp, u64) {
        let ahead = *lock(&self.ahead);
        let (now, ms) = caretaker::real_clock();
        (now + ahead, ms + ahead.as_millis() as u64)
    }
}
