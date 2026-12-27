//! Builds `dist/RoomwrightSetup.exe`: the release programs, each with an icon
//! and a version, packed into one installer.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, ensure};
use roomwright_setup::{CONSOLE, FILES, UNINSTALLER, VERSION};
use rw_win::resources::{About, stamp};
use sha2::{Digest, Sha256};

use crate::{build, root};

const SETUP: &str = "RoomwrightSetup.exe";

pub fn run() -> anyhow::Result<()> {
    let root = root()?;
    let dist = root.join("dist");
    let payload = dist.join("payload");
    fs::create_dir_all(&payload)?;

    build(&["roomwright-console", "roomwright-uninstall"], true, None)?;
    finish(root, CONSOLE, "Roomwright teacher console", &payload)?;
    finish(root, UNINSTALLER, "Removes Roomwright", &payload)?;
    fs::copy(root.join("LICENSE"), payload.join("LICENSE.txt"))?;
    for entry in fs::read_dir(&payload)? {
        let name = entry?.file_name();
        ensure!(FILES.iter().any(|file| name == *file), "{name:?} doesn't belong in the payload");
    }

    build(&["RoomwrightSetup"], true, Some(&payload))?;
    let setup = finish(root, SETUP, "Roomwright setup", &dist)?;
    let bytes = fs::read(&setup)?;
    let sum: String = Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect();
    fs::write(dist.join(format!("{SETUP}.sha256")), format!("{sum}  {SETUP}\n"))?;
    println!("{} ({:.1} MB)\nSHA-256 {sum}", setup.display(), bytes.len() as f64 / 1e6);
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
