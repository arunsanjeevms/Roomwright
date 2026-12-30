//! Makes the illustrated guide out of the chapters in `guide/`.
//!
//! - `guide check` only looks whether the chapters fit the program.
//! - `guide page <file>` writes one page with everything in it, for the installer.
//! - `guide site <folder>` writes the page and its pictures for the website.
//!
//! All of them fail if a feature isn't explained, a picture or a link is missing, or a
//! name in bold type isn't one that the program shows.

mod chapters;
mod check;
mod page;
mod program;

use std::{env, error::Error, fs, path::Path, process::ExitCode};

use chapters::Guide;
use page::Pictures;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> ExitCode {
    let words: Vec<String> = env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    // The program is always built from the sources that it reads.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    match run(&root, &words) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}

fn run(root: &Path, words: &[&str]) -> Result<()> {
    let guide = Guide::read(root)?;
    let problems = check::problems(root, &guide)?;
    if !problems.is_empty() {
        return Err(format!("{}\n{} problems", problems.join("\n"), problems.len()).into());
    }
    match words {
        ["check"] => println!("{}", check::summary(&guide)),
        ["page", file] => {
            let page = page::write(root, &guide, Pictures::Inside)?;
            fs::write(file, &page)?;
            println!("{file} ({:.1} MB)", page.len() as f64 / 1e6);
        }
        ["site", folder] => {
            let folder = Path::new(folder);
            fs::create_dir_all(folder)?;
            fs::write(folder.join("index.html"), page::write(root, &guide, Pictures::Beside)?)?;
            page::copy_pictures(root, &guide, folder)?;
            println!("{}", folder.display());
        }
        _ => return Err("use: guide check | page <file> | site <folder>".into()),
    }
    Ok(())
}
