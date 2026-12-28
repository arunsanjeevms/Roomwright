//! Files for people: named after what is in them, and never overwritten.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

/// More copies than anyone would want of the same name.
const MOST_COPIES: usize = 100;

/// Turns any text into the name of a file that Windows accepts, without an ending.
pub fn file_name(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .take(80)
        .collect();
    let clean = clean.trim().trim_end_matches('.').to_owned();
    if clean.is_empty() { "PC".to_owned() } else { clean }
}

/// Writes a file without ever replacing one: if the name is taken, it counts up.
/// The folder is made if needed. Says where the file is.
pub fn save_new(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ending = path.extension().map(|ending| format!(".{}", ending.to_string_lossy()));
    let ending = ending.unwrap_or_default();
    for number in 1..=MOST_COPIES {
        let path = match number {
            1 => path.to_owned(),
            number => path.with_file_name(format!("{stem} ({number}){ending}")),
        };
        match File::create_new(&path) {
            Ok(mut file) => {
                file.write_all(bytes)?;
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_become_safe_file_names() {
        assert_eq!(file_name(r"Year 8 / A:B?"), "Year 8 _ A_B_");
        assert_eq!(file_name(r"..\..\evil"), ".._.._evil");
        assert_eq!(file_name("Zoë."), "Zoë");
        assert_eq!(file_name(" . "), "PC");
    }

    #[test]
    fn no_file_is_ever_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let wanted = folder.path().join("Pictures").join("Amira 10.30.jpg");
        let first = save_new(&wanted, b"one").unwrap();
        let second = save_new(&wanted, b"two").unwrap();
        assert_eq!(first, wanted);
        assert_eq!(second, wanted.with_file_name("Amira 10.30 (2).jpg"));
        assert_eq!(
            (fs::read(first).unwrap(), fs::read(second).unwrap()),
            (b"one".into(), b"two".into())
        );
    }
}
