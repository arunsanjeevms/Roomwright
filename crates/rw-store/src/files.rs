//! Files for people: named after what is in them, and never overwritten by accident.

use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

/// Windows sorts where files come from into zones. This is the internet, and what is
/// above it is trusted even less.
const INTERNET: u32 = 3;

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

/// Writes a file without ever replacing one: if the name is taken, it counts up. The
/// folder is made if needed. Says where the file is.
pub fn save_new(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let path = reserve_name(path)?;
    fs::write(&path, bytes)?;
    Ok(path)
}

/// Makes something under a name that is still free: "Plan.docx", "Plan (2).docx" and so
/// on. `make` has to fail if the name is taken.
pub fn with_free_name(
    wanted: &Path,
    make: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let (stem, ending) = split_name(wanted);
    let mut path = wanted.to_owned();
    for number in 2..1000 {
        match make(&path) {
            // If a folder has the name, Windows only says that access is denied.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists || path.exists() => {
                path.set_file_name(format!("{stem} ({number}){ending}"));
            }
            made => return made.map(|()| path),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Takes a free name with an empty file, so that nobody else can have it.
pub fn reserve_name(wanted: &Path) -> io::Result<PathBuf> {
    with_free_name(wanted, |path| {
        fs::OpenOptions::new().write(true).create_new(true).open(path).map(drop)
    })
}

/// Parts "Plan.docx" into "Plan" and ".docx".
pub fn split_name(path: &Path) -> (String, String) {
    let text = |part: &OsStr| part.to_string_lossy().into_owned();
    let stem = path.file_stem().map(text).unwrap_or_default();
    (stem, path.extension().map(|ending| format!(".{}", text(ending))).unwrap_or_default())
}

/// Puts a file in the place of another, also on another drive. If one of them is in use,
/// it tries for about two seconds: something that looks for viruses may have it.
pub fn move_over(from: &Path, to: &Path) -> io::Result<()> {
    for _ in 0..20 {
        match fs::rename(from, to) {
            Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
                fs::copy(from, to)?;
                let _ = fs::remove_file(from);
                return Ok(());
            }
            // Windows says that access is denied if it's the second one that is in use.
            Err(error) if is_in_use(&error) || error.kind() == io::ErrorKind::PermissionDenied => {
                thread::sleep(Duration::from_millis(100));
            }
            result => return result,
        }
    }
    fs::rename(from, to)
}

/// Whether it failed because a program has the file open.
pub fn is_in_use(error: &io::Error) -> bool {
    const SHARING_VIOLATION: i32 = 32;
    const LOCK_VIOLATION: i32 = 33;
    matches!(error.raw_os_error(), Some(SHARING_VIOLATION | LOCK_VIOLATION))
}

/// Windows keeps the zone of a file in a second stream of it.
fn zone_of(file: &Path) -> PathBuf {
    let mut stream = file.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    stream.into()
}

/// Whether Windows has noted that a file came from the internet.
pub fn is_from_internet(file: &Path) -> bool {
    let note = fs::read(zone_of(file)).unwrap_or_default();
    let note = String::from_utf8_lossy(&note);
    let mut zones = note.lines().filter_map(|line| line.trim().strip_prefix("ZoneId="));
    zones.any(|zone| zone.trim().parse::<u32>().is_ok_and(|zone| zone >= INTERNET))
}

/// Notes that a file came from the internet, as browsers do. Programs then open it with
/// care, and Windows checks it before it runs. Drives without NTFS can't keep the note.
pub fn mark_from_internet(file: &Path) {
    let note = format!("[ZoneTransfer]\r\nZoneId={INTERNET}\r\n");
    if let Err(error) = fs::write(zone_of(file), note) {
        tracing::warn!(%error, "the drive can't keep where a file came from");
    }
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

    #[test]
    fn a_name_that_is_taken_gets_a_number() {
        let folder = tempfile::tempdir().unwrap();
        let plan = folder.path().join("Plan.docx");
        for expected in ["Plan.docx", "Plan (2).docx", "Plan (3).docx"] {
            assert_eq!(reserve_name(&plan).unwrap(), folder.path().join(expected));
        }
        let ignore = folder.path().join(".gitignore");
        reserve_name(&ignore).unwrap();
        assert!(reserve_name(&ignore).unwrap().ends_with(".gitignore (2)"));
        // A folder takes a name as well.
        fs::create_dir(folder.path().join("Notes")).unwrap();
        assert!(reserve_name(&folder.path().join("Notes")).unwrap().ends_with("Notes (2)"));
        assert!(reserve_name(&folder.path().join("nowhere").join("a")).is_err());
    }

    #[test]
    fn a_file_takes_the_place_of_another_unless_that_is_in_use() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = tempfile::tempdir().unwrap();
        let (from, to) = (folder.path().join("from"), folder.path().join("to"));
        fs::write(&from, "new").unwrap();
        fs::write(&to, "old").unwrap();
        let open = fs::OpenOptions::new().read(true).share_mode(1).open(&to).unwrap();
        fs::rename(&from, &to).unwrap_err();
        let busy = fs::rename(&to, folder.path().join("other")).unwrap_err();
        assert!(is_in_use(&busy), "{busy:?}");
        // It waits for a while.
        let closing = thread::spawn(move || {
            thread::sleep(Duration::from_millis(250));
            drop(open);
        });
        move_over(&from, &to).unwrap();
        closing.join().unwrap();
        assert_eq!((fs::read(&to).unwrap(), from.exists()), (b"new".to_vec(), false));
    }

    #[test]
    fn the_note_about_the_internet_goes_along() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("Plan.docx");
        fs::write(&file, "rain").unwrap();
        assert!(!is_from_internet(&file));
        mark_from_internet(&file);
        assert!(is_from_internet(&file));
        assert_eq!(fs::read(&file).unwrap(), b"rain");
        let moved = folder.path().join("Moved.docx");
        move_over(&file, &moved).unwrap();
        assert!(is_from_internet(&moved));
        // The school's own network isn't the internet.
        let note = "[ZoneTransfer]\r\nZoneId=1\r\nHostUrl=about:internet\r\n";
        fs::write(zone_of(&moved), note).unwrap();
        assert!(!is_from_internet(&moved) && !is_from_internet(&folder.path().join("none")));
    }
}
