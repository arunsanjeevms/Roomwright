//! Compiles the installer's window, and packs the programs it installs.
//!
//! `cargo xtask dist` names the folder with those programs in `RW_PAYLOAD`.
//! Without it the installer still builds, but has nothing to install.

use std::{collections::HashMap, env, fmt::Write, fs, path::PathBuf};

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
    let mut list = "pub static PAYLOAD: &[Packed] = &[\n".to_owned();
    if let Some(folder) = env::var_os("RW_PAYLOAD").map(PathBuf::from) {
        println!("cargo:rerun-if-changed={}", folder.display());
        let mut files: Vec<PathBuf> = fs::read_dir(&folder)
            .expect("RW_PAYLOAD is a folder")
            .map(|entry| entry.expect("it can be read").path())
            .collect();
        files.sort();
        for (index, path) in files.iter().enumerate() {
            println!("cargo:rerun-if-changed={}", path.display());
            let bytes = fs::read(path).expect("the file can be read");
            let packed = out.join(format!("{index}.z"));
            fs::write(&packed, miniz_oxide::deflate::compress_to_vec_zlib(&bytes, 9))
                .expect("the build folder can be written");
            let name = path.file_name().expect("it is a file").to_string_lossy();
            let length = bytes.len();
            writeln!(
                list,
                "Packed {{ name: {name:?}, length: {length}, bytes: include_bytes!({packed:?}) }},"
            )
            .expect("text can always grow");
        }
    }
    list.push_str("];\n");
    fs::write(out.join("payload.rs"), list).expect("the build folder can be written");
}
