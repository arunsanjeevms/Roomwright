//! Draws the installer's window for the guide.
//!
//! Usage: `cargo run --example setup-shots -- <folder> [scale]`

#[path = "../tests/common/mod.rs"]
mod common;

use std::{error::Error, path::PathBuf};

use common::{FromTeachers, MOMENT, Pretend, Shown};
use roomwright_setup::window::{Page, Theme};
use rw_proto::Role;
use rw_ui::offscreen::Stage;
use slint::{Global, language::ColorScheme};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().ok_or("which folder?")?);
    let scale: f32 = args.next().map_or(Ok(1.0), |scale| scale.parse())?;
    let (stage, teachers) = (Stage::set_up()?, FromTeachers::new());
    teachers.file("Room 12.rwenrol", Role::Teacher, 24);
    for (scheme, theme) in [(ColorScheme::Light, "light"), (ColorScheme::Dark, "dark")] {
        let save = |name: &str, shown: &Shown| -> Result<(), Box<dyn Error>> {
            Theme::get(&shown.window).invoke_choose(scheme);
            let actor = stage.show(&shown.window, 580.0, 500.0, scale)?;
            actor.wait(MOMENT);
            actor.save(&folder.join(format!("setup-{name}-{theme}.png")))
        };
        let shown = Shown::open(Pretend::default(), false, None, false);
        save("choose", &shown)?;
        shown.window.set_page(Page::Teacher);
        save("teacher", &shown)?;
        shown.window.set_page(Page::Done);
        save("teacher-done", &shown)?;
        save("student-first", &Shown::open(Pretend::default(), true, None, false))?;
        let stick = Pretend { beside: Some(teachers.folder()), ..Default::default() };
        save("student", &Shown::open(stick.clone(), true, None, false))?;
        let shown =
            Shown::open(Pretend { is_administrator: true, ..stick.clone() }, true, None, true);
        shown.catch_up();
        save("student-done", &shown)?;
        let problem = Some("setup.exe needs administrator rights, and nobody agreed to that");
        let shown = Shown::open(Pretend { problem, ..stick }, true, None, false);
        shown.window.invoke_install();
        shown.catch_up();
        save("student-refused", &shown)?;
        println!("{theme}: {:?}", shown.done());
    }
    Ok(())
}
