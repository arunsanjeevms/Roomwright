//! A made-up PC, as the desk sees it.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

use rw_media::{
    CaptureError, Frame, Grab, ScreenSource,
    camera::{Camera, CameraError, Portrait, PortraitCamera},
    voice::{Microphone, SoundError, Speaker},
};
use rw_policy::apps::TrustedDirs;
use rw_proto::{
    HardwareAddress, InputEvent, KeyStep, MediaPacket, MonitorChoice, MonitorInfo, Part,
    PowerAction, Reply, RunCommand, RunningProgram, ScreenState, Shell, StudentStatus,
    SystemReport, TerminalSize,
};
use rw_student::{
    AskAgain, Cameras, CommandLine, Disk, InFront, InUse, Inventory, Machine, MachineRules, News,
    OpenPage, OpenProgram, Platform, ProcessCost, Scene, ShellSetting, SimulatedShell, Sounds,
    made_up_parts, made_up_report,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use super::{
    files::OwnFiles,
    screens::{self, Facts, Job, SIZE, Screens, Switched, lock},
    share::ClassShare,
    voice,
};

/// Drawing never takes this long. The thread has ended, then.
const PATIENCE: Duration = Duration::from_secs(5);
/// Overnight somebody has taken a memory module out of this one.
const ROBBED: usize = 20;
const STOLEN: &str = "DIMM B1";
/// Nobody can be seen here.
const WITHOUT_CAMERA: usize = screens::SILENT;
/// Another program already uses this one.
const BUSY_CAMERA: usize = 9;
const CAMERA_SIZE: (u32, u32) = (480, 360);
const LEAVING: &str = "the practice class is over";

pub struct PracticePc {
    seat: usize,
    jobs: mpsc::Sender<Job>,
    facts: Arc<Facts>,
    files: Arc<OwnFiles>,
    share: Arc<ClassShare>,
    power: UnboundedSender<PowerAction>,
}

impl PracticePc {
    /// Whoever holds the receiver has to switch the PC off when it says so.
    pub fn new(screens: &Screens, seat: usize) -> (Self, UnboundedReceiver<PowerAction>) {
        let (power, wishes) = unbounded_channel();
        let pc = Self {
            seat,
            jobs: screens.jobs.clone(),
            facts: Arc::clone(&screens.facts[seat]),
            files: Arc::clone(&screens.files[seat]),
            share: Arc::clone(&screens.share),
            power,
        };
        (pc, wishes)
    }

    fn send(&self, job: Job) {
        // Nobody listens any more while the class is leaving.
        let _ = self.jobs.send(job);
    }

    /// What the PC is called.
    pub fn name(seat: usize) -> String {
        format!("LAB-{:02}", seat + 1)
    }

    pub fn switched(&self, how: Switched) {
        self.send(Job::Switch(self.seat, how));
    }

    fn in_use(&self) -> screens::InUse {
        let (reply, answer) = mpsc::sync_channel(1);
        self.send(Job::InUse(self.seat, reply));
        answer.recv_timeout(PATIENCE).unwrap_or_default()
    }
}

/// What belongs to this PC.
pub fn parts(seat: usize) -> Vec<Part> {
    made_up_parts(seat as u32 + 1)
}

/// Which programs have their windows open on this PC.
fn programs(seat: usize, jobs: &mpsc::Sender<Job>) -> Vec<RunningProgram> {
    let (reply, answer) = mpsc::sync_channel(1);
    let _ = jobs.send(Job::Run { seat, command: RunCommand::Programs, reply });
    match answer.recv_timeout(PATIENCE) {
        Ok(Ok(Reply::Programs(programs))) => programs,
        _ => Vec::new(),
    }
}

pub fn monitor() -> MonitorInfo {
    MonitorInfo {
        name: "Made-up monitor".into(),
        left: 0,
        top: 0,
        width: SIZE.0,
        height: SIZE.1,
        primary: true,
    }
}

impl Platform for PracticePc {
    fn open_screen(&self) -> Result<Box<dyn ScreenSource>, CaptureError> {
        Ok(Box::new(MadeUpPictures {
            seat: self.seat,
            jobs: self.jobs.clone(),
            facts: Arc::clone(&self.facts),
            seen: HashMap::new(),
        }))
    }

    fn status(&self) -> StudentStatus {
        lock(&self.facts.status).clone()
    }

    fn show(&self, scene: &Scene) {
        self.send(Job::Show(self.seat, Box::new(scene.clone())));
    }

    fn show_shared(&self, packet: MediaPacket, again: &AskAgain) {
        self.share.play(packet, again, &self.jobs);
    }

    fn lock_input(&self, _locked: bool) -> Result<(), String> {
        Ok(())
    }

    fn input(&self, event: InputEvent, _monitor: MonitorChoice) {
        self.send(Job::Input(self.seat, event));
    }

    fn press_keys(&self, steps: &[KeyStep]) -> Result<(), String> {
        for step in steps {
            match step {
                KeyStep::Press { modifiers, key } => {
                    self.send(Job::Press(self.seat, *modifiers, *key));
                }
                KeyStep::Text(text) => {
                    for letter in text.chars() {
                        self.send(Job::Input(self.seat, InputEvent::Text(letter)));
                    }
                }
                KeyStep::Pause { milliseconds } => {
                    thread::sleep(Duration::from_millis(u64::from(*milliseconds)));
                }
            }
        }
        Ok(())
    }

    fn clipboard(&self) -> Result<String, String> {
        Ok(lock(&self.facts.copied).clone())
    }

    fn set_clipboard(&self, text: &str) -> Result<(), String> {
        text.clone_into(&mut lock(&self.facts.copied));
        Ok(())
    }

    fn run(&self, command: &RunCommand) -> Result<Reply, String> {
        let (reply, answer) = mpsc::sync_channel(1);
        self.send(Job::Run { seat: self.seat, command: command.clone(), reply });
        answer.recv_timeout(PATIENCE).unwrap_or_else(|_| Err(LEAVING.into()))
    }

    fn disk(&self) -> Arc<dyn Disk> {
        self.files.clone()
    }

    fn limit_volume(&self, loudest: Option<u8>) {
        self.send(Job::Limit(self.seat, loudest));
    }

    fn tell(&self, news: &News) {
        self.send(Job::Tell(self.seat, news.clone()));
    }

    fn open_shell(
        &self,
        shell: Shell,
        _size: TerminalSize,
    ) -> Result<Arc<dyn CommandLine>, String> {
        let (seat, jobs) = (self.seat, Mutex::new(self.jobs.clone()));
        let setting = ShellSetting {
            user: self.status().user.unwrap_or_default(),
            pc: Self::name(seat),
            home: self.files.home(),
            programs: Box::new(move || programs(seat, &lock(&jobs))),
        };
        Ok(Arc::new(SimulatedShell::open(setting, shell)))
    }
}

impl Sounds for PracticePc {
    fn open_speaker(&self) -> Result<Box<dyn Speaker>, SoundError> {
        Ok(voice::speaker(&self.facts))
    }

    fn open_microphone(&self) -> Result<Box<dyn Microphone>, SoundError> {
        Ok(voice::microphone(&self.facts, self.seat))
    }
}

impl Cameras for PracticePc {
    fn has_camera(&self) -> bool {
        self.seat != WITHOUT_CAMERA
    }

    fn open_camera(&self) -> Result<Box<dyn Camera>, CameraError> {
        if self.seat == BUSY_CAMERA {
            return Err(CameraError::InUse);
        }
        let (width, height) = CAMERA_SIZE;
        let portrait = Portrait::new(self.seat as u32, width, height);
        Ok(Box::new(PortraitCamera::new(portrait)))
    }

    /// A student sees it, but it is in no picture of their screen.
    fn show_camera(&self, _picture: &Frame) {}
}

impl InUse for PracticePc {
    fn programs(&self) -> Vec<OpenProgram> {
        self.in_use().programs
    }

    fn end(&self, process: u32, force: bool) -> Result<(), String> {
        self.send(Job::End { seat: self.seat, process, force });
        Ok(())
    }

    fn pages(&self) -> Vec<OpenPage> {
        self.in_use().page.into_iter().collect()
    }

    /// There are no private windows on a made-up PC.
    fn page_to_note(&self, window: u64) -> Option<OpenPage> {
        self.in_use().page.filter(|page| page.window == window)
    }

    fn in_front(&self) -> Option<InFront> {
        self.in_use().front
    }

    fn leave(&self, page: &OpenPage, instead: Option<&str>) -> Result<(), String> {
        let (page, instead) = (page.clone(), instead.map(str::to_owned));
        self.send(Job::Leave { seat: self.seat, page, instead });
        Ok(())
    }

    fn trusted(&self) -> TrustedDirs {
        TrustedDirs::new(r"C:\Windows", r"C:\Program Files\Roomwright").expect("both are folders")
    }
}

impl Machine for PracticePc {
    fn can(&self, _action: PowerAction) -> Result<(), String> {
        Ok(())
    }

    fn power(&self, action: PowerAction, _force: bool) -> Result<(), String> {
        self.power.send(action).map_err(|_| LEAVING.into())
    }

    fn cards(&self) -> Vec<HardwareAddress> {
        // The first bits say that no manufacturer has given this number away. The report
        // tells the same one.
        vec![HardwareAddress([0x02, 0, 0, 0, 0, self.seat as u8 + 1])]
    }

    /// Nothing about Windows changes. All that shows on a made-up PC is that its
    /// browser can't reach anything.
    fn enforce(&self, rules: &MachineRules) -> Vec<String> {
        self.send(Job::Offline(self.seat, rules.block_internet));
        Vec::new()
    }

    fn processes(&self) -> Vec<ProcessCost> {
        self.in_use().costs
    }

    fn equipment(&self) -> Inventory {
        let mut parts = parts(self.seat);
        if self.seat == ROBBED {
            parts.retain(|part| part.place.as_deref() != Some(STOLEN));
        }
        Inventory { parts, unread: Vec::new() }
    }

    fn report(&self) -> SystemReport {
        let user = self.status().user;
        let parts = self.equipment().parts;
        made_up_report(self.seat as u32 + 1, &Self::name(self.seat), user.as_deref(), &parts)
    }
}

struct MadeUpPictures {
    seat: usize,
    jobs: mpsc::Sender<Job>,
    facts: Arc<Facts>,
    /// The number of the last picture for each choice.
    seen: HashMap<MonitorChoice, u64>,
}

impl ScreenSource for MadeUpPictures {
    fn monitors(&mut self) -> Result<Vec<MonitorInfo>, CaptureError> {
        Ok(vec![monitor()])
    }

    fn next_frame(
        &mut self,
        choice: MonitorChoice,
        timeout: Duration,
    ) -> Result<Grab, CaptureError> {
        if let MonitorChoice::Index(index @ 1..) = choice {
            return Err(CaptureError::NoSuchMonitor(index));
        }
        let screen = lock(&self.facts.status).screen;
        if screen != ScreenState::Live {
            // Whatever comes next is a new picture.
            self.seen.clear();
            thread::sleep(timeout);
            return Ok(Grab::Blocked(screen));
        }
        let (reply, answer) = mpsc::sync_channel(1);
        let seen = self.seen.get(&choice).copied().unwrap_or(0);
        let job = Job::Picture { seat: self.seat, seen, reply };
        let answer = self.jobs.send(job).ok().and_then(|()| answer.recv_timeout(PATIENCE).ok());
        match answer {
            Some(Some((number, frame))) => {
                self.seen.insert(choice, number);
                Ok(Grab::Frame(frame))
            }
            Some(None) => {
                thread::sleep(timeout);
                Ok(Grab::Unchanged)
            }
            None => {
                thread::sleep(timeout);
                Ok(Grab::Blocked(ScreenState::Unavailable))
            }
        }
    }
}
