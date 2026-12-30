//! Compiles the installer's window, and puts the programs in that it installs.
//!
//! `cargo xtask dist` packs those and names the archive in `RW_PAYLOAD`. Without it the
//! installer still builds, but has nothing to install.

use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
};

fn main() {
    let shared = PathBuf::from("../../crates/rw-ui/ui");
    println!("cargo:rerun-if-changed={}", shared.display());
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_edition((1, 19))
        // Tests find controls by the names a screen reader uses.
        .with_debug_info(env::var("PROFILE").as_deref() != Ok("release"))
        .with_library_paths(HashMap::from([("rw".to_owned(), shared)]));
    if let Err(error) = slint_build::compile_with_config("ui/setup.slint", config) {
        eprintln!("{error}");
        std::process::exit(1);
    }

    println!("cargo:rerun-if-env-changed=RW_PAYLOAD");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets this"));
    let packed = env::var_os("RW_PAYLOAD").map(|path| {
        println!("cargo:rerun-if-changed={}", Path::new(&path).display());
        fs::read(path).expect("the archive can be read")
    });
    let archive = out.join("programs.pack");
    fs::write(archive, packed.unwrap_or_default()).expect("the build folder can be written");
}
