//! The real PC, as the desk sees it: what belongs to whoever is signed in.

use std::{
    cell::RefCell,
    fmt::Display,
    io,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use jiff::Timestamp;
use rw_media::{
    CaptureError, DesktopSource, Frame, ScreenSource, TestPattern,
    camera::{Camera, CameraError, DefaultCamera, has_camera},
    monitors,
    voice::{DefaultMicrophone, DefaultSpeaker, Microphone, SoundError, Speaker},
};
use rw_policy::apps::TrustedDirs;
use rw_proto::{
    InputEvent, KeyStep, MediaPacket, MonitorChoice, Power, PowerAction, Reply, RunCommand,
    ScreenState, Shell, StudentStatus, TerminalSize,
};
use rw_student::{
    AskAgain, Cameras, CommandLine, Disk, InFront, InUse, News, OpenPage, OpenProgram, Platform,
    Player, Scene, SimulatedPc, Sounds,
};
use rw_win::{
    WinError, accounts,
    browsers::{self, Browsers},
    clipboard, desktop, folders,
    input::{self, Injector, InputLock, InputQueue},
    launch,
    running::{self, WindowWatcher},
    sound::{self, SoundLimit},
    system::{self, AppWatcher},
    terminal::{self, Terminal},
};

use crate::{SceneInbox, disk::RealDisk};

/// How much of this PC is real.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Practice {
    /// Whatever would disturb the person at this PC is only logged: locking,
    /// remote input, changes to the clipboard and the sound, closing programs,
    /// switching off and the like. Files go to a folder that is only for practising.
    pub careful: bool,
    /// Shows a made-up screen, program and user instead of the real ones.
    pub test_picture: bool,
}

struct Facts {
    screen: DesktopSource,
    apps: AppWatcher,
}

pub struct RealPc {
    windows: SceneInbox,
    user: Option<String>,
    is_admin: bool,
    facts: Mutex<Facts>,
    open: Mutex<WindowWatcher>,
    /// Where this PC keeps Windows and Roomwright.
    trusted: TrustedDirs,
    lock: Mutex<Option<InputLock>>,
    input: InputQueue,
    /// Decodes a shared screen, for as long as there is one.
    player: Mutex<Option<Player>>,
    sound: Mutex<SoundLimit>,
    /// Takes whatever must not reach this PC during practice.
    stand_in: Option<SimulatedPc>,
    test_picture: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn in_words(error: impl Display) -> String {
    tracing::warn!(%error, "Windows refused");
    error.to_string()
}

fn trusted_folders() -> Option<TrustedDirs> {
    let own = std::env::current_exe().ok()?;
    TrustedDirs::new(&folders::windows().to_string_lossy(), &own.parent()?.to_string_lossy())
}

fn pass_on(injector: &mut Injector, event: InputEvent, monitor: MonitorChoice) {
    let monitors = monitors().unwrap_or_default();
    if let Err(error) = injector.apply(event, monitor, &monitors) {
        // Windows shields programs that run with more rights than this one.
        tracing::debug!(%error, "input could not be passed on");
    }
}

impl RealPc {
    pub fn new(practice: Practice, windows: SceneInbox) -> Self {
        Self {
            windows,
            user: system::user_name().ok(),
            is_admin: accounts::is_admin(),
            facts: Mutex::new(Facts { screen: DesktopSource::new(), apps: AppWatcher::default() }),
            open: Mutex::default(),
            trusted: trusted_folders().expect("programs have a full path"),
            lock: Mutex::default(),
            input: InputQueue::new(pass_on).expect("Windows can start a thread"),
            player: Mutex::default(),
            sound: Mutex::default(),
            stand_in: (practice.careful || practice.test_picture).then(|| SimulatedPc::new(1)),
            test_picture: practice.test_picture,
        }
    }
}

impl Platform for RealPc {
    fn open_screen(&self) -> Result<Box<dyn ScreenSource>, CaptureError> {
        Ok(if self.test_picture {
            Box::new(TestPattern::new(1, 1280, 720))
        } else {
            Box::new(DesktopSource::new())
        })
    }

    fn status(&self) -> StudentStatus {
        if self.test_picture
            && let Some(stand_in) = &self.stand_in
        {
            return stand_in.status();
        }
        let mut facts = lock(&self.facts);
        let screen = facts.screen.state();
        let is_live = screen == ScreenState::Live;
        StudentStatus {
            user: self.user.clone(),
            is_admin: self.is_admin,
            active_app: if is_live { facts.apps.in_front().map(|app| app.name) } else { None },
            idle_seconds: system::idle_time().as_secs().try_into().unwrap_or(u32::MAX),
            screen,
            monitors: monitors().unwrap_or_default(),
            ..StudentStatus::default()
        }
    }

    fn show(&self, scene: &Scene) {
        if scene.shared.is_none() {
            // It holds on to a whole picture, and perhaps a video.
            *lock(&self.player) = None;
        }
        self.windows.put(scene.clone());
    }

    fn show_shared(&self, packet: MediaPacket, again: &AskAgain) {
        let mut player = lock(&self.player);
        if player.is_none() {
            let windows = self.windows.clone();
            let started =
                Player::start(move |stream, showing| windows.put_view(stream, showing.into()));
            match started {
                Ok(started) => *player = Some(started),
                Err(error) => tracing::error!(%error, "a shared screen can't be shown"),
            }
        }
        if let Some(player) = &*player {
            player.play(packet, again.clone());
        }
    }

    fn lock_input(&self, locked: bool) -> Result<(), String> {
        tracing::info!(locked, practice = self.stand_in.is_some(), "keyboard and mouse");
        if let Some(stand_in) = &self.stand_in {
            return stand_in.lock_input(locked);
        }
        let mut held = lock(&self.lock);
        if !locked {
            *held = None;
        } else if held.is_none() {
            *held = Some(InputLock::engage().map_err(in_words)?);
        }
        Ok(())
    }

    fn input(&self, event: InputEvent, monitor: MonitorChoice) {
        if let Some(stand_in) = &self.stand_in {
            tracing::debug!(?event, "input while practising");
            return stand_in.input(event, monitor);
        }
        self.input.add(event, monitor);
    }

    fn press_keys(&self, steps: &[KeyStep]) -> Result<(), String> {
        tracing::info!(steps = steps.len(), practice = self.stand_in.is_some(), "keys");
        match &self.stand_in {
            Some(stand_in) => stand_in.press_keys(steps),
            None => input::press_keys(steps).map_err(in_words),
        }
    }

    fn clipboard(&self) -> Result<String, String> {
        match &self.stand_in {
            Some(stand_in) => stand_in.clipboard(),
            None => clipboard::text().map_err(in_words),
        }
    }

    fn set_clipboard(&self, text: &str) -> Result<(), String> {
        match &self.stand_in {
            Some(stand_in) => stand_in.set_clipboard(text),
            None => clipboard::set_text(text).map_err(in_words),
        }
    }

    fn run(&self, command: &RunCommand) -> Result<Reply, String> {
        tracing::debug!(?command, practice = self.stand_in.is_some(), "running");
        match &self.stand_in {
            Some(stand_in) => stand_in.run(command),
            None => run(command),
        }
    }

    fn limit_volume(&self, loudest: Option<u8>) {
        match &self.stand_in {
            Some(stand_in) => stand_in.limit_volume(loudest),
            None => lock(&self.sound).set(loudest),
        }
    }

    fn tell(&self, news: &News) {
        self.windows.tell(news.clone());
    }

    fn disk(&self) -> Arc<dyn Disk> {
        match &self.stand_in {
            Some(stand_in) => stand_in.disk(),
            None => Arc::new(RealDisk),
        }
    }

    fn open_shell(&self, shell: Shell, size: TerminalSize) -> Result<Arc<dyn CommandLine>, String> {
        tracing::info!(shell = shell.label(), practice = self.stand_in.is_some(), "command line");
        match &self.stand_in {
            Some(stand_in) => stand_in.open_shell(shell, size),
            None => Ok(Arc::new(RealShell::open(shell, size)?)),
        }
    }
}

impl Sounds for RealPc {
    fn open_speaker(&self) -> Result<Box<dyn Speaker>, SoundError> {
        match &self.stand_in {
            Some(stand_in) => stand_in.open_speaker(),
            None => Ok(Box::new(DefaultSpeaker::open()?)),
        }
    }

    fn open_microphone(&self) -> Result<Box<dyn Microphone>, SoundError> {
        tracing::info!(practice = self.stand_in.is_some(), "the microphone goes on for a call");
        match &self.stand_in {
            Some(stand_in) => stand_in.open_microphone(),
            None => Ok(Box::new(DefaultMicrophone::open()?)),
        }
    }
}

impl Cameras for RealPc {
    fn has_camera(&self) -> bool {
        self.stand_in.as_ref().map_or_else(has_camera, Cameras::has_camera)
    }

    fn open_camera(&self) -> Result<Box<dyn Camera>, CameraError> {
        tracing::info!(practice = self.stand_in.is_some(), "the camera goes on");
        match &self.stand_in {
            Some(stand_in) => stand_in.open_camera(),
            None => Ok(Box::new(DefaultCamera::open()?)),
        }
    }

    fn show_camera(&self, picture: &Frame) {
        self.windows.put_own(picture);
    }
}

thread_local! {
    /// Windows wants the same thread to ask about browsers each time. `None` until the
    /// first question, and whenever it didn't work.
    static BROWSERS: RefCell<Option<Browsers>> = const { RefCell::new(None) };
}

fn with_browsers<T>(ask: impl FnOnce(&mut Browsers) -> Result<T, WinError>) -> Option<T> {
    let answer = BROWSERS.with_borrow_mut(|browsers| {
        let mut reader = match browsers.take() {
            Some(reader) => reader,
            None => Browsers::new()?,
        };
        let answer = ask(&mut reader)?;
        *browsers = Some(reader);
        Ok::<_, WinError>(answer)
    });
    answer.map_err(in_words).ok()
}

fn open_page(page: browsers::Page) -> OpenPage {
    OpenPage { window: page.window, address: page.address, title: page.title }
}

/// What rules may close, and what may be noted. The guard and the observer ask for this,
/// each from a thread of their own.
impl InUse for RealPc {
    fn programs(&self) -> Vec<OpenProgram> {
        if let Some(stand_in) = &self.stand_in {
            return InUse::programs(stand_in);
        }
        let programs = lock(&self.open).programs().map_err(in_words).unwrap_or_default();
        let describe = |program: running::InWindow| OpenProgram {
            process: program.process,
            started: Timestamp::try_from(program.started).unwrap_or(Timestamp::UNIX_EPOCH),
            name: program.name,
            file: program.file,
            path: Some(program.path),
            product: program.product,
        };
        programs.into_iter().map(describe).collect()
    }

    fn end(&self, process: u32, force: bool) -> Result<(), String> {
        tracing::info!(process, force, practice = self.stand_in.is_some(), "ending a program");
        match &self.stand_in {
            Some(stand_in) => stand_in.end(process, force),
            None => running::end_copy(process, force).map_err(in_words),
        }
    }

    fn pages(&self) -> Vec<OpenPage> {
        if let Some(stand_in) = &self.stand_in {
            return stand_in.pages();
        }
        with_browsers(Browsers::pages).unwrap_or_default().into_iter().map(open_page).collect()
    }

    fn page_to_note(&self, window: u64) -> Option<OpenPage> {
        if let Some(stand_in) = &self.stand_in {
            return stand_in.page_to_note(window);
        }
        with_browsers(|browsers| browsers.page_to_note(window)).flatten().map(open_page)
    }

    fn in_front(&self) -> Option<InFront> {
        if let Some(stand_in) = &self.stand_in {
            return InUse::in_front(stand_in);
        }
        let app = lock(&self.facts).apps.in_front()?;
        Some(InFront { window: app.window, name: app.name, file: app.file })
    }

    fn leave(&self, page: &OpenPage, instead: Option<&str>) -> Result<(), String> {
        tracing::info!(practice = self.stand_in.is_some(), "leaving a page");
        match &self.stand_in {
            Some(stand_in) => stand_in.leave(page, instead),
            None => browsers::leave(page.window, instead),
        }
    }

    fn trusted(&self) -> TrustedDirs {
        self.stand_in.as_ref().map_or_else(|| self.trusted.clone(), InUse::trusted)
    }
}

/// A command line of Windows, with the rights of whoever is signed in.
struct RealShell(Terminal);

impl RealShell {
    fn open(shell: Shell, size: TerminalSize) -> Result<Self, String> {
        let (program, arguments): (_, &[&str]) = match shell {
            Shell::CommandPrompt => (terminal::command_prompt(), &[]),
            Shell::PowerShell => (terminal::powershell(), &["-NoLogo"]),
        };
        let folder = folders::profile().map_err(in_words)?;
        let size = (size.columns, size.rows);
        Terminal::open(&program, arguments, &folder, size).map(Self).map_err(in_words)
    }
}

impl CommandLine for RealShell {
    fn read(&self, into: &mut [u8]) -> io::Result<usize> {
        self.0.read(into)
    }

    fn type_in(&self, keys: &str) -> io::Result<()> {
        self.0.write(keys)
    }

    fn resize(&self, size: TerminalSize) {
        if let Err(error) = self.0.resize((size.columns, size.rows)) {
            tracing::warn!(%error, "a command line keeps its size");
        }
    }

    fn end(&self) {
        self.0.close();
    }
}

/// Does something once in the session of whoever is signed in.
fn run(command: &RunCommand) -> Result<Reply, String> {
    match command {
        RunCommand::Open(what) => {
            launch::open(&what.what, &what.arguments).map_err(in_words)?;
        }
        RunCommand::Programs => {
            return running::programs().map(Reply::Programs).map_err(in_words);
        }
        RunCommand::Close { file, force } => {
            let closing = running::close(file, *force).map_err(in_words)?;
            return Ok(Reply::Closed { name: closing.name, left: closing.left });
        }
        RunCommand::Volume(percent) => sound::set_volume(*percent).map_err(in_words)?,
        RunCommand::ShowDesktop => desktop::show().map_err(in_words)?,
        RunCommand::Screensaver(true) => desktop::start_screensaver().map_err(in_words)?,
        RunCommand::Screensaver(false) => desktop::stop_screensaver().map_err(in_words)?,
        RunCommand::Power(Power { action: PowerAction::Lock, .. }) => {
            desktop::lock().map_err(in_words)?;
        }
        RunCommand::Power(Power { action: PowerAction::SignOut, force, .. }) => {
            desktop::sign_out(*force).map_err(in_words)?;
        }
        // The caretaker sees to these, and the desk to the limit.
        RunCommand::Power(_) | RunCommand::StayOn | RunCommand::LimitVolume(_) => {
            return Err("this can't be done for one user".into());
        }
    }
    Ok(Reply::Done)
}

#[cfg(test)]
mod tests {
    use rw_proto::files::Folder;

    use super::*;

    /// Everything here is also what an agent does on the PC where it's developed,
    /// so nothing may get through.
    #[test]
    fn nothing_gets_through_while_practising() {
        let practice = Practice { careful: true, test_picture: true };
        let pc = RealPc::new(practice, SceneInbox::new(|| ()));
        pc.lock_input(true).unwrap();
        assert!(lock(&pc.lock).is_none());
        pc.input(InputEvent::Text('a'), MonitorChoice::Primary);
        pc.press_keys(&[KeyStep::Text("hello".into())]).unwrap();
        pc.set_clipboard("copied").unwrap();
        assert_eq!(pc.clipboard().unwrap(), "copied");
        let lock_it = Power { action: PowerAction::Lock, seconds: 0, force: false };
        for command in [
            RunCommand::Volume(3),
            RunCommand::Screensaver(true),
            RunCommand::ShowDesktop,
            RunCommand::Close { file: "starhopper.exe".into(), force: true },
            RunCommand::Power(lock_it),
        ] {
            pc.run(&command).unwrap();
        }
        pc.limit_volume(Some(10));
        // Neither the real loudspeakers nor the real microphone.
        let stand_in = pc.stand_in.as_ref().unwrap();
        let (_speaker, _microphone) = (pc.open_speaker().unwrap(), pc.open_microphone().unwrap());
        assert!(stand_in.is_listened_to());
        assert_eq!(pc.status().user.as_deref(), Some("student1"));
        for folder in [Folder::Documents, Folder::Other(r"C:\Windows".into())] {
            let practice = std::env::temp_dir().join("Roomwright practice");
            assert!(pc.disk().folder(&folder).unwrap().starts_with(practice));
        }
        let size = TerminalSize::new(80, 25);
        let shells =
            [Shell::CommandPrompt, Shell::PowerShell].map(|shell| pc.open_shell(shell, size));
        assert_eq!((shells.iter().flatten().count(), stand_in.open_shells()), (2, 2));
        assert!(stand_in.is_locked());
        assert_eq!(stand_in.pressed().len(), 2);
        assert_eq!((stand_in.ran().len(), stand_in.loudest()), (5, Some(10)));
    }

    /// This only looks, except for what must not work anyway.
    #[test]
    fn the_real_pc_tells_what_runs() {
        run(&RunCommand::StayOn).unwrap_err();
        let Reply::Programs(programs) = run(&RunCommand::Programs).unwrap() else {
            panic!("that is no list of programs");
        };
        assert!(!programs.is_empty());
    }

    #[test]
    fn the_real_status_knows_the_user_and_monitors() {
        let pc = RealPc::new(Practice::default(), SceneInbox::new(|| ()));
        let status = pc.status();
        assert!(status.user.is_some_and(|user| !user.is_empty()));
        assert!(!status.locked && !status.eyes_up);
    }
}
