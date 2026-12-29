//! A recording as a folder of numbered pictures. Their names say when they were taken.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

const DAY: u64 = 24 * 60 * 60 * 1000;

/// What a picture is called, such as `000012 10.15.03.jpg`.
pub fn picture_name(number: usize, (hour, minute, second): (i8, i8, i8)) -> String {
    format!("{number:06} {hour:02}.{minute:02}.{second:02}.jpg")
}

/// The time of day in a name, in milliseconds.
fn time_in(name: &str) -> Option<u64> {
    let (number, rest) = name.strip_suffix(".jpg")?.split_once(' ')?;
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|it| it.is_ascii_digit());
    let parts: Vec<&str> = rest.split('.').collect();
    let [hour, minute, second] = parts[..] else { return None };
    if ![number, hour, minute, second].into_iter().all(is_number) {
        return None;
    }
    let part = |text: &str, most: u64| text.parse::<u64>().ok().filter(|it| *it < most);
    let seconds = part(hour, 24)? * 3600 + part(minute, 60)? * 60 + part(second, 60)?;
    Some(seconds * 1000)
}

/// Whether a file was made as a picture of a recording.
pub fn is_picture_name(name: &str) -> bool {
    time_in(name).is_some()
}

/// A folder of pictures to look through.
pub struct PictureFolder {
    folder: PathBuf,
    /// When each one is due, in milliseconds after the first.
    pictures: Vec<(u64, String)>,
}

impl PictureFolder {
    pub fn open(folder: &Path) -> io::Result<Self> {
        let names =
            fs::read_dir(folder)?.filter_map(|entry| entry.ok()?.file_name().into_string().ok());
        let mut taken: Vec<(String, u64)> =
            names.filter_map(|name| time_in(&name).map(|time| (name, time))).collect();
        taken.sort();
        let mut pictures: Vec<(u64, String)> = Vec::with_capacity(taken.len());
        let first = taken.first().map_or(0, |(_, time)| *time);
        let (mut days, mut before) = (0, first);
        for (name, time) in taken {
            // It went on past midnight.
            if time < before {
                days += DAY;
            }
            before = time;
            // Several in one second follow each other closely.
            let due = days + time - first;
            let due = pictures.last().map_or(due, |(last, _)| due.max(last + 1));
            pictures.push((due, name));
        }
        Ok(Self { folder: folder.to_owned(), pictures })
    }

    /// When each picture is due, in milliseconds after the first.
    pub fn times(&self) -> impl ExactSizeIterator<Item = u64> + '_ {
        self.pictures.iter().map(|(time, _)| *time)
    }

    /// One picture as JPEG.
    pub fn read(&self, index: usize) -> io::Result<Vec<u8>> {
        let (_, name) = self.pictures.get(index).ok_or(io::ErrorKind::NotFound)?;
        fs::read(self.folder.join(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_a_film_of_its_pictures() {
        let folder = tempfile::tempdir().unwrap();
        for (number, clock) in [(1, (23, 59, 58)), (2, (23, 59, 58)), (3, (0, 0, 3))] {
            fs::write(folder.path().join(picture_name(number, clock)), [number as u8]).unwrap();
        }
        for other in ["notes.txt", "holiday.jpg", "000004 25.00.00.jpg", "x 10.00.00.jpg"] {
            fs::write(folder.path().join(other), "").unwrap();
        }
        let pictures = PictureFolder::open(folder.path()).unwrap();
        assert_eq!(pictures.times().collect::<Vec<_>>(), [0, 1, 5000]);
        assert_eq!(pictures.read(2).unwrap(), [3]);
        assert!(pictures.read(3).is_err());
        assert_eq!(picture_name(12, (9, 5, 3)), "000012 09.05.03.jpg");
    }
}
