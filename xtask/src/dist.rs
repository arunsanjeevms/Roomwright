//! Builds `dist/RoomwrightSetup.exe`: the release programs, each with an icon
//! and a version, and the illustrated guide, packed into one installer.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, ensure};
use roomwright_setup::{
    AGENT, ALL_FILES, CONSOLE, GUIDE, LICENCE, STUDENT, UNINSTALLER, VERSION, archive,
};
use rw_win::resources::{About, stamp};
use sha2::{Digest, Sha256};

use crate::{build, root};

const SETUP: &str = "RoomwrightSetup.exe";

pub fn run() -> anyhow::Result<()> {
    let root = root()?;
    let dist = root.join("dist");
    let payload = dist.join("payload");
    fs::create_dir_all(&payload)?;

    // It takes the least time, and it fails if the guide doesn't fit the program.
    guide(root, &payload.join(GUIDE))?;
    let programs = [
        (CONSOLE, "Roomwright teacher console"),
        (STUDENT, "Roomwright on a student PC"),
        // Windows shows this name beside the sign near the clock.
        (AGENT, "Roomwright"),
        (UNINSTALLER, "Removes Roomwright"),
    ];
    let names: Vec<_> = programs.iter().map(|(name, _)| name.trim_end_matches(".exe")).collect();
    build(&names, true, None)?;
    for (name, description) in programs {
        finish(root, name, description, &payload)?;
    }
    fs::copy(root.join("LICENSE"), payload.join(LICENCE))?;
    for entry in fs::read_dir(&payload)? {
        let name = entry?.file_name();
        ensure!(
            ALL_FILES.iter().any(|file| name == *file),
            "{name:?} doesn't belong in the payload"
        );
    }

    let read = |name| Ok((name, fs::read(payload.join(name))?));
    let files = ALL_FILES.into_iter().map(read).collect::<anyhow::Result<Vec<_>>>()?;
    let packed = root.join("target/programs.pack");
    fs::write(&packed, archive::make(&files)?)?;
    build(&["RoomwrightSetup"], true, Some(&packed))?;
    let setup = finish(root, SETUP, "Roomwright setup", &dist)?;
    let bytes = fs::read(&setup)?;
    let sum: String = Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect();
    fs::write(dist.join(format!("{SETUP}.sha256")), format!("{sum}  {SETUP}\n"))?;
    println!("{} ({:.1} MB)\nSHA-256 {sum}", setup.display(), bytes.len() as f64 / 1e6);
    Ok(())
}

/// Writes the illustrated guide as one file. Its generator has a workspace of its own.
fn guide(root: &Path, to: &Path) -> anyhow::Result<()> {
    let manifest = root.join("tools/guide/Cargo.toml");
    let status = Command::new(env!("CARGO"))
        .args(["run", "--locked", "--quiet", "--manifest-path"])
        .arg(manifest)
        .args(["--", "page"])
        .arg(to)
        .env("CARGO_TARGET_DIR", root.join("target/guide"))
        .status()?;
    ensure!(status.success(), "the guide has mistakes");
    Ok(())
}

/// Copies a built program and gives it what Windows shows about it.
fn finish(root: &Path, name: &str, description: &str, to: &Path) -> anyhow::Result<PathBuf> {
    let path = to.join(name);
    fs::copy(root.join("target/release").join(name), &path)
        .with_context(|| format!("copying {name}"))?;
    let mut version = VERSION.split('.').map(str::parse);
    let mut next = || version.next().context("the version has three numbers");
    let about = About {
        product: "Roomwright",
        description,
        company: "The Roomwright project",
        copyright: "GNU GPL, version 3 or later",
        file_name: name,
        version: [next()??, next()??, next()??],
    };
    let icon = fs::read(root.join("assets/roomwright.ico")).context("reading the icon")?;
    stamp(&path, &icon, &about)?;
    Ok(path)
}
