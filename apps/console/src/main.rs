#![windows_subsystem = "windows"]

use std::{
    cell::RefCell,
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, bail};
use jiff::tz::TimeZone;
use roomwright_console::{
    app::{App, Mailbox, NewFile, OpenPractice, Surroundings},
    files::Wanted,
    own_screen::{self, RealScreen},
    pictures::Pictures,
    practice::PracticeClass,
    recording_keys::{Kept, KeyChain},
};
use rw_console::{Console, ConsoleConfig, WindowPlace};
use rw_link::Identity;
use rw_media::h264;
use rw_student::DEFAULT_PORT;
use rw_win::{
    clipboard, closing,
    dialogs::{self, FileDialog, Pick},
    folders, launch, network,
    place::{Area, opening},
    secrets::{Scope, SecretFile},
    system,
};
use slint::{
    CloseRequestResponse, ComponentHandle, PhysicalPosition, PhysicalSize,
    winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent},
};
use tempfile::TempDir;
use zeroize::Zeroizing;

/// The windows are gone by then, so nobody could tell that the program still runs.
const LONGEST_FAREWELL: Duration = Duration::from_secs(10);

thread_local! {
    static CURRENT: RefCell<Weak<App>> = const { RefCell::new(Weak::new()) };
}

fn main() {
    if let Err(error) = run() {
        tracing::error!(error = format!("{error:#}"), "stopped");
        dialogs::tell("Roomwright can't start", &capital(&format!("{error:#}.")));
        std::process::exit(1);
    }
}

fn run() -> anyhow::Result<()> {
    let practice = std::env::args_os().nth(1).is_some_and(|option| option == "--practice");
    // The made-up class gets a console with a folder of its own, which goes away
    // with it. The real one's settings and key stay out of it.
    let own_folder = match practice {
        true => Some(TempDir::with_prefix("Roomwright practice ").context("making a folder")?),
        false => None,
    };
    let folder = match &own_folder {
        Some(own) => own.path().to_owned(),
        None => data_folder()?,
    };
    fs::create_dir_all(&folder).with_context(|| format!("creating {}", folder.display()))?;
    start_log(&folder);
    let identity = identity(&folder)?;

    // It takes a moment, and nobody should have to wait for it.
    std::thread::spawn(h264::probe);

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
    let keys = KeyChain::new(&folder);
    let mut config = ConsoleConfig {
        room: Arc::new(|folder| rw_win::files::room(folder).ok()),
        zone: TimeZone::system(),
        ..ConsoleConfig::new(folder)
    };
    if !practice {
        config.recordings = folders::videos()?.join("Roomwright");
    }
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
    let class = match practice {
        true => Some(runtime.block_on(PracticeClass::start(&handle))?),
        false => None,
    };

    slint::BackendSelector::new()
        .with_winit_window_attributes_hook(own_screen::window_attributes)
        .select()?;
    if !closing::protect_event_loop() {
        tracing::warn!("the event loop could not be protected");
    }
    let app = App::start(
        handle,
        events,
        pictures,
        mailbox,
        surroundings(practice, keys)?,
        runtime.handle().clone(),
    )?;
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
    slint::run_event_loop_until_quit()?;

    end_within(LONGEST_FAREWELL);
    CURRENT.set(Weak::new());
    drop(app);
    if let Some(class) = class {
        runtime.block_on(class.stop());
    }
    runtime.block_on(console.stop());
    runtime.shutdown_timeout(Duration::from_secs(1));
    Ok(())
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

/// Usually this user's own folder. `--folder <path>` uses another one, to try
/// things out without touching the real data. `--practice` uses neither.
fn data_folder() -> anyhow::Result<PathBuf> {
    let mut arguments = std::env::args_os().skip(1);
    match arguments.next() {
        None => Ok(folders::local_app_data()?.join("Roomwright").join("Console")),
        Some(option) if option == "--folder" => {
            arguments.next().map(PathBuf::from).context("--folder needs a path")
        }
        Some(other) => bail!("the option {} is unknown", other.display()),
    }
}

/// This console's key. One that can't be read is never replaced: every student
/// PC would stop trusting this console.
fn identity(folder: &Path) -> anyhow::Result<Identity> {
    let file = SecretFile::new(folder.join("console.rwkey"), "console identity", Scope::User);
    if let Some(stored) = file.load()? {
        let private = <[u8; 32]>::try_from(stored.as_slice())
            .map(Zeroizing::new)
            .ok()
            .context("this console's key file has the wrong length")?;
        return Ok(Identity::from_private(private)?);
    }
    let identity = Identity::generate()?;
    file.create(identity.private_bytes())?;
    Ok(identity)
}

fn start_log(folder: &Path) {
    // Without a log file the console still works.
    if let Ok(file) = rw_store::open_log(folder, "console") {
        let _ = tracing_subscriber::fmt().with_ansi(false).with_writer(Mutex::new(file)).try_init();
    }
}

fn surroundings(practice: bool, keys: KeyChain) -> anyhow::Result<Surroundings> {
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
            };
            let kind = |label: &str, endings: &[&str]| {
                Some((label.to_owned(), endings.iter().map(|&ending| ending.into()).collect()))
            };
            let kind = match wanted {
                Wanted::List => kind("Text file", &["txt"]),
                Wanted::Names => kind("CSV table", &["csv", "txt"]),
                Wanted::Recording => kind("Recordings", &["mp4", "mkv", "rwrec", "jpg"]),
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
        plays_video: Box::new(|| h264::probe().decode),
        sound_alarm: Box::new(rw_win::sound::alarm),
        open_practice: (!practice).then(|| -> OpenPractice {
            Box::new(|| {
                let program = std::env::current_exe()?;
                std::process::Command::new(program).arg("--practice").spawn().map(drop)
            })
        }),
        zone: TimeZone::system(),
    })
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
