//! The files of whoever is signed in.

use std::{
    fmt::Display,
    path::{Component, Path, PathBuf, Prefix},
};

use rw_proto::files::Folder;
use rw_student::Disk;
use rw_win::{files, folders, launch};

pub struct RealDisk;

fn in_words(error: impl Display) -> String {
    tracing::warn!(%error, "Windows refused");
    error.to_string()
}

/// A folder as a teacher writes it, such as `D:\Lessons` or `%USERPROFILE%\Lessons`.
fn full_path(text: &str) -> Result<PathBuf, String> {
    let mut filled = folders::filled_in(text.trim()).replace('/', "\\");
    // Alone, this would be whichever folder of the drive was used last.
    if filled.ends_with(':') {
        filled.push('\\');
    }
    let path = PathBuf::from(filled);
    // Neither devices nor a way around the rules for names.
    let is_plain = matches!(
        path.components().next(),
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::UNC(..))
    );
    if is_plain && path.is_absolute() {
        Ok(path)
    } else {
        Err(format!("{text} isn't the full path of a folder here"))
    }
}

impl Disk for RealDisk {
    fn folder(&self, folder: &Folder) -> Result<PathBuf, String> {
        match folder {
            Folder::Desktop => folders::desktop(),
            Folder::Documents => folders::documents(),
            Folder::Downloads => folders::downloads(),
            Folder::Pictures => folders::pictures(),
            Folder::Music => folders::music(),
            Folder::Videos => folders::videos(),
            Folder::Other(path) => return full_path(path),
        }
        .map_err(in_words)
    }

    fn incoming(&self) -> Result<PathBuf, String> {
        // Not in a folder that OneDrive copies elsewhere while it is only half there.
        let own = folders::local_app_data().map_err(in_words)?;
        Ok(own.join("Roomwright").join("Incoming"))
    }

    fn room(&self, folder: &Path) -> Result<u64, String> {
        files::room(folder).map_err(in_words)
    }

    fn settle_in(&self, file: &Path) {
        if let Err(error) = files::inherit_permissions(file) {
            tracing::warn!(%error, "a new file may be hard to use for others");
        }
    }

    fn recycle(&self, paths: &[PathBuf]) -> Vec<Result<(), String>> {
        match files::recycle(paths) {
            Ok(results) => results.into_iter().map(|result| result.map_err(in_words)).collect(),
            Err(error) => {
                let reason = in_words(error);
                paths.iter().map(|_| Err(reason.clone())).collect()
            }
        }
    }

    fn open(&self, what: &Path) -> Result<(), String> {
        launch::open_file(what).map_err(in_words)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_folder_has_its_place() {
        for folder in [
            Folder::Desktop,
            Folder::Documents,
            Folder::Downloads,
            Folder::Pictures,
            Folder::Music,
            Folder::Videos,
        ] {
            assert!(RealDisk.folder(&folder).unwrap().is_absolute(), "{folder:?}");
        }
        assert!(RealDisk.incoming().unwrap().ends_with(r"Roomwright\Incoming"));
    }

    #[test]
    fn only_full_paths_lead_somewhere() {
        let root = std::env::var("SystemRoot").unwrap();
        for (text, path) in [
            (r"D:\Lessons", r"D:\Lessons"),
            (" d: ", r"d:\"),
            ("D:/Lessons/3", r"D:\Lessons\3"),
            (r"\\server\homes\priya", r"\\server\homes\priya"),
            (r"%SystemRoot%\Temp", &format!(r"{root}\Temp")),
        ] {
            assert_eq!(full_path(text).unwrap(), Path::new(path), "{text}");
        }
        for text in [
            "Lessons",
            r"\Lessons",
            "D:Lessons",
            r"%no such name%\Lessons",
            r"\\.\PhysicalDrive0",
            r"\\?\D:\Lessons",
        ] {
            assert!(full_path(text).is_err(), "{text}");
        }
    }
}
