#![windows_subsystem = "windows"]

use std::{
    cell::RefCell,
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::Command,
    rc::{Rc, Weak},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, bail};
use jiff::{Timestamp, tz::TimeZone};
use roomwright_console::{
    app::{App, Mailbox, NewFile, OpenPractice, Surroundings},
    files::Wanted,
    kept_secrets::SecretFiles,
    own_screen::{self, RealScreen},
    pictures::Pictures,
    practice::PracticeClass,
    profiles::{FIRST, Hold, Profile, Profiles},
    recording_keys::{Kept, KeyChain},
    sign_in::SignIn,
    storage::SecretFor,
    teachers::{SignedIn, needs_sign_in},
};
use rw_console::{Console, ConsoleConfig, Sound, WindowPlace};
use rw_link::Identity;
use rw_media::h264;
use rw_student::{DEFAULT_PORT, PracticeFolder};
use rw_win::{
    clipboard, closing,
    dialogs::{self, FileDialog, Pick},
    folders, launch, network,
    place::{Area, opening},
    system,
};
use slint::{
    CloseRequestResponse, ComponentHandle, PhysicalPosition, PhysicalSize,
    winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent},
};
use tokio::runtime::Runtime;
use zeroize::Zeroizing;

/// The windows are gone by then, so nobody could tell that the program still runs.
const LONGEST_FAREWELL: Duration = Duration::from_secs(10);

thread_local! {
    static CURRENT: RefCell<Weak<App>> = const { RefCell::new(Weak::new()) };
}

/// Everything that is open while the main window is.
struct Running {
    app: Rc<App>,
    console: Console,
    class: Option<PracticeClass>,
    runtime: Runtime,
    /// The practice class's own folder goes away with it.
    _folder: Option<PracticeFolder>,
    /// Lets the next console open this folder.
    _hold: Option<Hold>,
}

struct Options {
    practice: bool,
    /// Usually this user's own folder. Another one is for trying things out without
    /// touching the real data.
    folder: Option<PathBuf>,
    /// The one that signs out may still be closing.
    signed_out: bool,
}

fn main() {
    // OpenSSH starts this program again to ask it for the password of a server.
    if rw_cloud::answer_if_asked() {
        return;
    }
    if let Err(error) = run() {
        tracing::error!(error = format!("{error:#}"), "stopped");
        dialogs::tell("Roomwright can't start", &capital(&format!("{error:#}.")));
        std::process::exit(1);
    }
}

fn run() -> anyhow::Result<()> {
    let options = options()?;
    // It takes a moment, and nobody should have to wait for it.
    std::thread::spawn(h264::probe);
    slint::BackendSelector::new()
        .with_winit_window_attributes_hook(own_screen::window_attributes)
        .select()?;
    if !closing::protect_event_loop() {
        tracing::warn!("the event loop could not be protected");
    }

    let running = Rc::new(RefCell::new(Ok(None)));
    let sign_in = if options.practice {
        *running.borrow_mut() = Ok(Some(open_practice()?));
        None
    } else {
        let root = match &options.folder {
            Some(folder) => folder.clone(),
            None => folders::local_app_data()?.join("Roomwright").join("Console"),
        };
        fs::create_dir_all(&root).with_context(|| format!("creating {}", root.display()))?;
        start_log(&root);
        let profiles = Profiles::new(root);
        let patience = if options.signed_out { LONGEST_FAREWELL } else { Duration::ZERO };
        let Some(hold) = profiles.hold(patience + Duration::from_secs(2))? else {
            bail!("it is already open in another window");
        };
        let teachers = profiles.list()?;
        if needs_sign_in(&teachers) {
            Some(ask_who(profiles, teachers, hold, &running)?)
        } else {
            let identity = profiles.open(FIRST, "")?;
            *running.borrow_mut() = Ok(Some(open_console(profiles, FIRST, identity, hold)?));
            None
        }
    };
    slint::run_event_loop_until_quit()?;

    end_within(LONGEST_FAREWELL);
    CURRENT.set(Weak::new());
    drop(sign_in);
    let running = std::mem::replace(&mut *running.borrow_mut(), Ok(None))?;
    let Some(Running { app, console, class, runtime, _folder, _hold }) = running else {
        // Nobody has signed in.
        return Ok(());
    };
    if app.signs_out()
        && let Err(error) = start_again(&options)
    {
        dialogs::tell("Roomwright didn't start again", &capital(&format!("{error}.")));
    }
    drop(app);
    if let Some(class) = class {
        runtime.block_on(class.stop());
    }
    runtime.block_on(console.stop());
    runtime.shutdown_timeout(Duration::from_secs(1));
    Ok(())
}

fn options() -> anyhow::Result<Options> {
    let mut options = Options { practice: false, folder: None, signed_out: false };
    let mut arguments = std::env::args_os().skip(1);
    while let Some(option) = arguments.next() {
        match option.to_str() {
            Some("--practice") => options.practice = true,
            Some("--signed-out") => options.signed_out = true,
            Some("--folder") => {
                let folder = arguments.next().context("--folder needs a path")?;
                options.folder = Some(folder.into());
            }
            _ => bail!("the option {} is unknown", option.display()),
        }
    }
    Ok(options)
}

/// The new one waits until this one has closed.
fn start_again(options: &Options) -> std::io::Result<()> {
    let mut again = Command::new(std::env::current_exe()?);
    if let Some(folder) = &options.folder {
        again.arg("--folder").arg(folder);
    }
    again.arg("--signed-out").spawn().map(drop)
}

/// Shows the window that asks who is teaching. It opens the console for them.
fn ask_who(
    profiles: Profiles,
    teachers: Vec<Profile>,
    hold: Hold,
    running: &Rc<RefCell<anyhow::Result<Option<Running>>>>,
) -> anyhow::Result<Rc<SignIn>> {
    let (all, running) = (profiles.clone(), Rc::clone(running));
    let sign_in = SignIn::new(profiles, teachers, move |id, identity| {
        let opened = open_console(all, id, identity, hold);
        if opened.is_err() {
            let _ = slint::quit_event_loop();
        }
        *running.borrow_mut() = opened.map(Some);
    })?;
    let window = sign_in.window();
    window.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        CloseRequestResponse::HideWindow
    });
    window.show()?;
    Ok(sign_in)
}

/// The made-up class gets a console with a folder of its own. The real one's settings
/// and key stay out of it.
fn open_practice() -> anyhow::Result<Running> {
    let folder = PracticeFolder::new();
    std::fs::create_dir_all(folder.path()).context("making a folder")?;
    start_log(folder.path());
    let config = ConsoleConfig::new(folder.path().to_owned());
    let running = open(config, Identity::generate()?, None)?;
    Ok(Running { _folder: Some(folder), ..running })
}

fn open_console(
    profiles: Profiles,
    id: u32,
    identity: Identity,
    hold: Hold,
) -> anyhow::Result<Running> {
    let mut config = ConsoleConfig::new(profiles.folder(id));
    config.recordings = folders::videos()?.join("Roomwright");
    if let Err(error) = profiles.learn(id, Timestamp::now()) {
        tracing::warn!(%error, "what colleagues know about the PCs can't be read");
    }
    let copy = Identity::from_private(Zeroizing::new(*identity.private_bytes()))?;
    let teacher = SignedIn { profiles, id, identity: Arc::new(copy) };
    let running = open(config, identity, Some(teacher))?;
    Ok(Running { _hold: Some(hold), ..running })
}

fn open(
    config: ConsoleConfig,
    identity: Identity,
    teacher: Option<SignedIn>,
) -> anyhow::Result<Running> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("starting the network threads")?;
    let mailbox = Mailbox::new(|| {
        let pump = || {
            if let Some(app) = CURRENT.with_borrow(Weak::upgrade) {
                app.pump();
            }
        };
        // This fails only while the program is closing.
        let _ = slint::invoke_from_event_loop(pump);
    });
    let pictures = Pictures::start(mailbox.signals()).context("starting the picture threads")?;
    let keys = KeyChain::new(&config.folder);
    let secrets = SecretFiles::new(&config.folder);
    let config = ConsoleConfig {
        room: Arc::new(|folder| rw_win::files::room(folder).ok()),
        zone: TimeZone::system(),
        sound: Sound::of_this_pc(),
        ..config
    };
    let started = runtime.block_on(Console::start(config, identity, pictures.handler()));
    let (console, events) = match started {
        Err(error) if error.is_in_use() => bail!("it is already open in another window"),
        started => started.context("opening your data")?,
    };
    let handle = console.handle();
    if handle.settings().display_name.is_empty() {
        let name = system::user_name().unwrap_or_else(|_| "Teacher".into());
        handle.change_settings(|settings| settings.display_name = name)?;
    }
    // Without them, everything else still works.
    let kept = keys.load().unwrap_or_else(|error| {
        tracing::error!(%error, "the keys for recordings can't be read");
        Kept { is_damaged: true, ..Kept::default() }
    });
    let has_lost_password = kept.current.is_none() && kept.is_damaged;
    handle.set_recording_keys(kept.current, kept.older);
    handle.set_sending_secret(secrets.load(SecretFor::Storage));
    handle.set_feed_secret(secrets.load(SecretFor::Events));
    handle.set_history_secret(secrets.load(SecretFor::History));
    let class = match teacher {
        None => Some(runtime.block_on(PracticeClass::start(&handle))?),
        Some(_) => None,
    };
    let around = surroundings(teacher, keys, secrets)?;
    let app = App::start(handle, events, pictures, mailbox, around, runtime.handle().clone())?;
    CURRENT.set(Rc::downgrade(&app));
    app.pump();
    let closing = Rc::downgrade(&app);
    app.window().window().on_close_requested(move || {
        if let Some(app) = closing.upgrade() {
            if !app.may_close() {
                return CloseRequestResponse::KeepWindowShown;
            }
            app.remember_view();
        }
        // Other windows may still be open, but go with the console.
        let _ = slint::quit_event_loop();
        CloseRequestResponse::HideWindow
    });
    app.window().window().on_winit_window_event(drag_and_drop);
    if has_lost_password {
        app.ask_for_password_again();
    }
    app.window().show()?;
    Ok(Running { app, console, class, runtime, _folder: None, _hold: None })
}

/// Takes in files that are dragged onto the main window. Every file comes by itself.
fn drag_and_drop(window: &slint::Window, event: &WindowEvent) -> EventResult {
    if let Some(app) = CURRENT.with_borrow(Weak::upgrade) {
        match event {
            WindowEvent::HoveredFile(_) => app.hovering(true),
            WindowEvent::HoveredFileCancelled => app.hovering(false),
            WindowEvent::DroppedFile(file) => {
                app.dropped(vec![file.clone()]);
                // The keyboard is still with the program that the file came from.
                window.with_winit_window(|window| window.focus_window());
            }
            _ => {}
        }
    }
    EventResult::Propagate
}

/// Ends the program at the latest after this time. Settings and the action log are
/// written as things happen, so nothing is lost.
fn end_within(limit: Duration) {
    std::thread::spawn(move || {
        std::thread::sleep(limit);
        tracing::error!("saying goodbye to the student PCs took too long");
        std::process::exit(1);
    });
}

fn start_log(folder: &Path) {
    // Without a log file the console still works.
    if let Ok(file) = rw_store::open_log(folder, "console") {
        let _ = tracing_subscriber::fmt().with_ansi(false).with_writer(Mutex::new(file)).try_init();
    }
}

fn surroundings(
    teacher: Option<SignedIn>,
    keys: KeyChain,
    secrets: SecretFiles,
) -> anyhow::Result<Surroundings> {
    let practice = teacher.is_none();
    Ok(Surroundings {
        place_window: Box::new(place_window),
        raise: Box::new(|window| {
            window.with_winit_window(|window| {
                if window.is_minimized() == Some(true) {
                    window.set_minimized(false);
                }
                window.focus_window();
            });
        }),
        ask_where: Box::new(|what, suggested_name, done| {
            let (title, kind, extension) = match what {
                NewFile::Enrolment => {
                    ("Save the enrolment file", "Roomwright enrolment file", "rwenrol")
                }
                NewFile::List => ("Save the list", "Text file", "txt"),
                NewFile::Names => ("Save the names", "CSV table", "csv"),
                NewFile::Film => ("Save a copy of the recording", "MP4 film", "mp4"),
                NewFile::Voices => ("Save a copy of the conversation", "WAV sound", "wav"),
                NewFile::Workbook => ("Save the report", "Excel workbook", "xlsx"),
                NewFile::Equipment => ("Save the equipment", "Excel workbook", "xlsx"),
                NewFile::Csv => ("Save the report", "CSV table", "csv"),
            };
            let dialog = FileDialog {
                pick: Pick::Save { suggested_name },
                title: title.into(),
                kind: Some((kind.into(), vec![extension.into()])),
            };
            dialog.show(move |chosen| {
                done(chosen.unwrap_or_else(|error| {
                    tracing::error!(%error, "the file dialog failed");
                    None
                }));
            });
        }),
        ask_which: Box::new(|wanted, done| {
            let (pick, title) = match wanted {
                Wanted::Files => (Pick::Open, "Files to hand out"),
                Wanted::Folders => (Pick::Folder, "Folders to hand out"),
                Wanted::Place => (Pick::Folder, "Where to save collected files"),
                Wanted::List => (Pick::Open, "A list with one entry on each line"),
                Wanted::Names => (Pick::Open, "A list with names for your PCs"),
                Wanted::Recording => (Pick::Open, "A recording to watch"),
                Wanted::RecordingFolder => (Pick::Folder, "Where to save recordings"),
                Wanted::Copies => (Pick::Folder, "Where to save the copies"),
                Wanted::KeyFile => (Pick::Open, "The private key for the server"),
            };
            let kind = |label: &str, endings: &[&str]| {
                Some((label.to_owned(), endings.iter().map(|&ending| ending.into()).collect()))
            };
            let kind = match wanted {
                Wanted::List => kind("Text file", &["txt"]),
                Wanted::Names => kind("CSV table", &["csv", "txt"]),
                Wanted::Recording => kind("Recordings", &["mp4", "mkv", "wav", "rwrec", "jpg"]),
                _ => None,
            };
            let dialog = FileDialog { pick, title: title.into(), kind };
            let chosen = |chosen: Result<Vec<PathBuf>, _>| {
                done(chosen.unwrap_or_else(|error| {
                    tracing::error!(%error, "the file dialog failed");
                    Vec::new()
                }));
            };
            match wanted {
                Wanted::Files | Wanted::Folders => dialog.show_several(chosen),
                _ => {
                    dialog.show(|one| chosen(one.map(Vec::from_iter)));
                }
            }
        }),
        search_targets: Box::new(|| {
            let addresses = network::local_addresses().unwrap_or_default();
            let to_all = |own: &network::LocalAddress| (own.broadcast(), DEFAULT_PORT).into();
            addresses.iter().map(to_all).collect::<Vec<SocketAddr>>()
        }),
        own_addresses: Box::new(|| {
            let name = system::computer_name().ok();
            let addresses = network::local_addresses().unwrap_or_default();
            name.into_iter().chain(addresses.iter().map(|own| own.address.to_string())).collect()
        }),
        picture_folder: folders::pictures()?.join("Roomwright"),
        documents: folders::documents()?,
        show_folder: Box::new(|folder| {
            launch::open_file(folder).map_err(|error| error.to_string())
        }),
        copy: Box::new(|text| clipboard::set_text(text).map_err(|error| error.to_string())),
        paste: Box::new(|| clipboard::text().map_err(|error| error.to_string())),
        screen: Box::new(RealScreen::new(practice)),
        keep_key: Box::new(move |key| keys.keep(key).map_err(|error| error.to_string())),
        keep_secret: Box::new(move |what, kept| {
            secrets.keep(what, kept).map_err(|error| error.to_string())
        }),
        plays_video: Box::new(|| h264::probe().decode),
        sound_alarm: Box::new(rw_win::sound::alarm),
        teacher,
        open_guide: Box::new(open_guide),
        open_practice: (!practice).then(|| -> OpenPractice {
            Box::new(|| {
                let program = std::env::current_exe()?;
                Command::new(program).arg("--practice").spawn().map(drop)
            })
        }),
        zone: TimeZone::system(),
    })
}

/// The guide was installed beside the program. A program that was built here shows the
/// one on the website.
fn open_guide() -> Result<(), String> {
    let beside = std::env::current_exe().map(|program| program.with_file_name("guide.html"));
    let opened = match beside {
        Ok(guide) if guide.exists() => launch::open_file(&guide),
        _ => launch::open("https://roomwright.arunsanjeev.dev/guide/", ""),
    };
    opened.map_err(|error| error.to_string())
}

fn place_window(window: &slint::Window, usual: (f32, f32), before: Option<WindowPlace>) {
    let area = before.map(|before| Area {
        left: before.left,
        top: before.top,
        width: before.width as i32,
        height: before.height as i32,
    });
    match opening(usual, area) {
        Ok(opening) => {
            let Area { left, top, width, height } = opening.area;
            window.set_position(PhysicalPosition::new(left, top));
            window.set_size(PhysicalSize::new(width as u32, height as u32));
            let was_maximised = before.is_some_and(|before| before.maximised);
            window.set_maximized(opening.maximised || was_maximised);
        }
        Err(error) => tracing::warn!(%error, "no place was found for a window"),
    }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}
