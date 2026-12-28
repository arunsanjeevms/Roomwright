//! A made-up student PC, for tests and for practising without a classroom. It
//! never looks at the real screen.

use std::{
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use rw_media::{CaptureError, Frame, ScreenSource, TestPattern};
use rw_proto::{
    HardwareAddress, InputEvent, KeyStep, MediaPacket, MediaPayload, MonitorChoice, PowerAction,
    Reply, RunCommand, RunningProgram, Shell, StreamId, StudentStatus, TerminalSize,
};

use crate::{
    AskAgain, CommandLine, Disk, Machine, News, Platform, Player, Scene, ShellSetting, Showing,
    SimulatedDisk, SimulatedShell, Watching,
};

/// How many of the last scenes it remembers.
const MEMORY: usize = 50;

/// What would have reached the PC's keyboard and mouse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pressed {
    Input(InputEvent, MonitorChoice),
    Keys(Vec<KeyStep>),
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
    programs: Mutex<Vec<RunningProgram>>,
    /// What was done here once, oldest first, and what the student was told of it.
    ran: Mutex<Vec<RunCommand>>,
    news: Mutex<Vec<News>>,
    loudest: Mutex<Option<u8>>,
    went: Mutex<Vec<(PowerAction, bool)>>,
    disk: Arc<SimulatedDisk>,
    shells: Mutex<Vec<Arc<SimulatedShell>>>,
    /// Why this PC can't do what it is asked.
    trouble: Mutex<Option<String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SimulatedPc {
    /// PCs with different seeds show different pictures.
    pub fn new(seed: u32) -> Self {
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
            programs: Mutex::new(vec![
                program("Writer", "writer.exe", "Where rain comes from - Writer", 182_000),
                program("Star Hopper", "starhopper.exe", "Star Hopper", 411_000),
                program("Clipboard helper", "cliphelp.exe", "", 9_000),
                RunningProgram {
                    essential: true,
                    ..program("Windows Explorer", "explorer.exe", "", 96_000)
                },
            ]),
            ran: Mutex::default(),
            news: Mutex::default(),
            loudest: Mutex::default(),
            went: Mutex::default(),
            disk: Arc::new(SimulatedDisk::new()),
            shells: Mutex::default(),
            trouble: Mutex::default(),
        }
    }

    /// A PC on whose screen nothing moves.
    pub fn still(seed: u32) -> Self {
        Self { pace: None, ..Self::new(seed) }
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

    /// How many command lines are open.
    pub fn open_shells(&self) -> usize {
        lock(&self.shells).iter().filter(|shell| !shell.has_ended()).count()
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
        let position = programs.iter().position(|running| running.file == file);
        let Some(position) = position else {
            return Err(format!("{file} isn't running here"));
        };
        let (name, essential) = (programs[position].name.clone(), programs[position].essential);
        if essential {
            return Err(format!("{name} belongs to Windows and can't be closed"));
        }
        let asks = file == "writer.exe" && !force;
        if !asks {
            programs.remove(position);
        }
        Ok(Reply::Closed { name, left: u32::from(asks) })
    }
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
            RunCommand::Programs => Ok(Reply::Programs(lock(&self.programs).clone())),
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
        let programs = lock(&self.programs).clone();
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
        // The first bits say that no manufacturer has given this number away.
        let [_, _, a, b] = self.seed.to_be_bytes();
        vec![HardwareAddress([0x02, 0, 0, 0, a, b])]
    }
}
