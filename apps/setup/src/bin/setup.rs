//! The installer that people download.

#![windows_subsystem = "windows"]

use std::{
    process::{Command, ExitCode},
    thread,
};

use anyhow::{Context, bail};
use roomwright_setup::{CONSOLE, Packed, Places, SetupError, VERSION, install};
use rw_win::{closing, dialogs};
use slint::ComponentHandle;

slint::include_modules!();
include!(concat!(env!("OUT_DIR"), "/payload.rs"));

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err((silent, error)) => {
            if !silent {
                dialogs::tell("Roomwright can't be installed", &format!("{error:#}."));
            }
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), (bool, anyhow::Error)> {
    let (mut silent, mut on_desktop) = (false, false);
    for option in std::env::args().skip(1) {
        match option.as_str() {
            "--silent" => silent = true,
            "--desktop-shortcut" => on_desktop = true,
            other => {
                let options = "It knows --silent and --desktop-shortcut";
                return Err((silent, anyhow::anyhow!("the option {other} is unknown. {options}")));
            }
        }
    }
    let work = || {
        let places = Places::usual()?;
        if silent { set_up(&places, on_desktop) } else { show(places) }
    };
    work().map_err(|error| (silent, error))
}

fn set_up(places: &Places, on_desktop: bool) -> anyhow::Result<()> {
    if PAYLOAD.is_empty() {
        bail!("this installer was built without the programs. Use “cargo xtask dist”");
    }
    let unpacked = PAYLOAD.iter().map(|packed| Ok((packed.name, packed.unpack()?)));
    let files = unpacked.collect::<Result<Vec<_>, SetupError>>()?;
    Ok(install(places, &files, on_desktop)?)
}

fn show(places: Places) -> anyhow::Result<()> {
    slint::BackendSelector::new().select()?;
    closing::protect_event_loop();
    let window = SetupWindow::new()?;
    window.set_version(VERSION.into());
    window.set_installed(places.installed().unwrap_or_default().into());
    window.set_folder(places.folder.display().to_string().into());
    let size: usize = PAYLOAD.iter().map(|packed| packed.length).sum();
    window.set_megabytes(size.div_ceil(1_000_000) as i32);

    let (weak, console) = (window.as_weak(), places.folder.join(CONSOLE));
    window.on_install(move |on_desktop| {
        let (weak, places) = (weak.clone(), places.clone());
        thread::spawn(move || {
            let result = set_up(&places, on_desktop);
            let _ = weak.upgrade_in_event_loop(move |window| match result {
                Ok(()) => window.set_step(Step::Done),
                Err(error) => {
                    window.set_problem(format!("Nothing was changed: {error:#}.").into());
                    window.set_step(Step::Ready);
                }
            });
        });
    });
    window.on_open(move |practice| {
        let arguments = practice.then_some("--practice");
        let started = Command::new(&console).args(arguments).spawn();
        if let Err(error) = started.context("starting Roomwright") {
            dialogs::tell("Roomwright didn't start", &format!("{error:#}."));
        }
        let _ = slint::quit_event_loop();
    });
    window.on_leave(|| {
        let _ = slint::quit_event_loop();
    });
    window.run()?;
    Ok(())
}
