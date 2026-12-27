use std::{
    fs::{self, File},
    io,
    path::Path,
};

/// A log larger than this is put aside when the program starts.
const LIMIT: u64 = 4 * 1024 * 1024;

/// Opens a program's log for adding to. One older log is kept beside it.
pub fn open_log(folder: &Path, name: &str) -> io::Result<File> {
    fs::create_dir_all(folder)?;
    let path = folder.join(format!("{name}.log"));
    if fs::metadata(&path).is_ok_and(|log| log.len() > LIMIT) {
        fs::rename(&path, folder.join(format!("{name}.old.log")))?;
    }
    File::options().create(true).append(true).open(path)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn a_log_grows_until_it_is_put_aside() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("console.log");
        for _ in 0..2 {
            open_log(folder.path(), "console").unwrap().write_all(b"line\n").unwrap();
        }
        assert_eq!(fs::read(&path).unwrap(), b"line\nline\n");

        File::options().write(true).open(&path).unwrap().set_len(LIMIT + 1).unwrap();
        open_log(folder.path(), "console").unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        assert_eq!(fs::metadata(folder.path().join("console.old.log")).unwrap().len(), LIMIT + 1);
    }
}
