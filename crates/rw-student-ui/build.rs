use std::{collections::HashMap, path::PathBuf};

fn main() {
    let shared = PathBuf::from("../rw-ui/ui");
    println!("cargo:rerun-if-changed={}", shared.display());
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_edition((1, 19))
        // Tests find controls by the names a screen reader uses.
        .with_debug_info(std::env::var("PROFILE").as_deref() != Ok("release"))
        .with_library_paths(HashMap::from([("rw".to_owned(), shared)]));
    if let Err(error) = slint_build::compile_with_config("ui/app.slint", config) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
