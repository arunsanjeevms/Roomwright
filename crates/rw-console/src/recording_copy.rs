//! Saves recordings as ordinary files, which every player opens.

use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use bytes::Bytes;
use rw_media::{Frame, H264Encoder, MediaError, Scaler, jpeg};
use rw_proto::MediaPayload;
use rw_record::{
    Film, FilmError, FilmWriter, Header, Kind, Parameters, PictureFolder, RecordingKey, Sound,
};
use rw_store::move_over;

use crate::recorder::MOST_PIXELS;

/// How good pictures stay when they become a film.
const QUALITY: u8 = 75;
/// How long the last picture of a folder is shown.
const LAST: u64 = 1000;

/// Writes the recording in this file or folder of pictures as an MP4 file. An existing
/// one is replaced, but only once the new one is complete.
///
/// `progress` hears how much is done, from 0 to 1, and says whether to go on. The result
/// is whether it was allowed to.
pub fn save_as_mp4(
    from: &Path,
    keys: &[RecordingKey],
    to: &Path,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<bool, FilmError> {
    replace(to, |out| {
        if from.is_dir() {
            return film_of_pictures(from, out, &mut progress);
        }
        Film::open_path(from, keys)?.copy_to(Kind::Mp4, out, &mut progress)
    })
}

/// The same for a conversation, as a WAV file.
pub fn save_as_wav(
    from: &Path,
    keys: &[RecordingKey],
    to: &Path,
    progress: impl FnMut(f32) -> bool,
) -> Result<bool, FilmError> {
    replace(to, |out| Sound::open_path(from, keys)?.copy_to(out, progress))
}

/// Puts a new file in the place of an older one once `write` has completed it.
fn replace(
    to: &Path,
    write: impl FnOnce(File) -> Result<Option<File>, FilmError>,
) -> Result<bool, FilmError> {
    let part = Part::new(to);
    let out = File::options().read(true).write(true).create(true).truncate(true).open(&part.0)?;
    let written = write(out)?;
    let Some(file) = written else { return Ok(false) };
    file.sync_all()?;
    drop(file);
    move_over(&part.0, to)?;
    Ok(true)
}

/// A file that isn't complete yet. It goes away unless it gets its real name.
struct Part(PathBuf);

impl Part {
    fn new(to: &Path) -> Self {
        let mut name = to.as_os_str().to_owned();
        name.push(".part");
        Self(name.into())
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn film_of_pictures(
    folder: &Path,
    out: File,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Option<File>, FilmError> {
    let pictures = PictureFolder::open(folder)?;
    let times: Vec<u64> = pictures.times().collect();
    let mut frames = Frames::default();
    let (is_key, first) = frames.next(&pictures.read(0)?)?;
    let parameters = Parameters::find(&first).filter(|_| is_key).ok_or(FilmError::Damaged)?;
    let (width, height) = frames.size.unwrap_or_default();
    let header = Header {
        width: width.next_multiple_of(2),
        height: height.next_multiple_of(2),
        parameters,
        began: taken(folder),
        title: folder.file_name().unwrap_or_default().to_string_lossy().into_owned(),
    };
    let mut writer = FilmWriter::new(Kind::Mp4, out, header)?;
    writer.add(0, true, &first)?;
    for (index, time) in times.iter().enumerate().skip(1) {
        if !progress(index as f32 / times.len() as f32) {
            return Ok(None);
        }
        let (is_key, data) = frames.next(&pictures.read(index)?)?;
        writer.add(*time, is_key, &data)?;
    }
    progress(1.0);
    Ok(Some(writer.finish(times.last().map_or(LAST, |last| last + LAST))?))
}

/// When the first picture was saved, in milliseconds since 1970.
fn taken(folder: &Path) -> i64 {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let saved = files.filter_map(|file| {
        let is_picture = rw_record::is_picture_name(&file.file_name().to_string_lossy());
        file.metadata().ok().filter(|_| is_picture)?.modified().ok()
    });
    let since = saved.min().and_then(|first| first.duration_since(UNIX_EPOCH).ok());
    since.map_or(0, |since| since.as_millis() as i64)
}

/// Turns JPEG pictures into a video in which they all have the same size.
struct Frames {
    encoder: H264Encoder,
    scaler: Scaler,
    size: Option<(u32, u32)>,
}

impl Default for Frames {
    fn default() -> Self {
        Self { encoder: H264Encoder::for_recording(QUALITY), scaler: Scaler::new(), size: None }
    }
}

impl Frames {
    fn next(&mut self, picture: &[u8]) -> Result<(bool, Bytes), FilmError> {
        let frame = jpeg::decode(picture, MOST_PIXELS).map_err(|_| FilmError::Damaged)?;
        let size = *self.size.get_or_insert(frame.size());
        let frame = if frame.size() == size { frame } else { self.fitted(&frame, size)? };
        match self.encoder.encode(&frame, false) {
            Ok(Some(MediaPayload::H264 { key, data })) => Ok((key, data)),
            Ok(_) => Err(cannot("this PC can't make videos")),
            Err(error) => Err(cannot(error)),
        }
    }

    /// The screen had another size for a while. Its picture goes into the middle.
    fn fitted(&mut self, frame: &Frame, (width, height): (u32, u32)) -> Result<Frame, FilmError> {
        let inner = self.scaler.fit(frame, width, height).map_err(cannot::<MediaError>)?;
        let mut whole = Frame::filled(width, height, [0, 0, 0, 255]).map_err(cannot)?;
        let left = (width - inner.width) as usize / 2 * 4;
        let top = (height - inner.height) as usize / 2;
        let (long, short) = (width as usize * 4, inner.width as usize * 4);
        let rows = whole.pixels.chunks_exact_mut(long).skip(top);
        for (row, line) in rows.zip(inner.pixels.chunks_exact(short)) {
            row[left..left + short].copy_from_slice(line);
        }
        Ok(whole)
    }
}

fn cannot<E: Into<Box<dyn std::error::Error + Send + Sync>>>(error: E) -> FilmError {
    FilmError::File(io::Error::other(error))
}

#[cfg(test)]
mod tests {
    use rw_media::{TestPattern, h264::probe};
    use rw_record::picture_name;

    use super::*;

    fn picture(folder: &Path, number: usize, second: i8, (width, height): (u32, u32)) {
        let frame = TestPattern::new(4, width, height).frame_at(number as u64);
        let name = picture_name(number, (10, 15, second));
        fs::write(folder.join(name), jpeg::encode(&frame, 80).unwrap()).unwrap();
    }

    #[test]
    fn pictures_become_a_film() {
        if !probe().encode {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let from = folder.path().join("Amira 10.15.03");
        fs::create_dir(&from).unwrap();
        // The second one is from another screen.
        for (number, second, size) in [(1, 3, (320, 180)), (2, 4, (200, 400)), (3, 9, (320, 180))] {
            picture(&from, number, second, size);
        }
        let to = folder.path().join("film.mp4");
        let mut heard = Vec::new();
        let note = |done| {
            heard.push(done);
            true
        };
        assert!(save_as_mp4(&from, &[], &to, note).unwrap());
        assert_eq!(heard.last(), Some(&1.0));
        assert!(heard.is_sorted(), "{heard:?}");
        let film = Film::open_path(&to, &[]).unwrap();
        let times: Vec<u64> = film.pictures().iter().map(|picture| picture.time).collect();
        assert_eq!((times, film.length()), (vec![0, 1000, 6000], 7000));
        assert_eq!((film.header().width, film.header().height), (320, 180));
        assert_eq!(film.header().title, "Amira 10.15.03");
        assert!(film.header().began > 1_700_000_000_000);
    }

    #[test]
    fn nothing_is_left_of_a_copy_that_was_stopped() {
        if !probe().encode {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let from = folder.path().join("pictures");
        fs::create_dir(&from).unwrap();
        for number in 1..4 {
            picture(&from, number, number as i8, (320, 180));
        }
        let to = folder.path().join("film.mp4");
        fs::write(&to, "an older one").unwrap();
        assert!(!save_as_mp4(&from, &[], &to, |_| false).unwrap());
        assert!(save_as_mp4(&folder.path().join("gone.mp4"), &[], &to, |_| true).is_err());
        let empty = folder.path().join("empty");
        fs::create_dir(&empty).unwrap();
        assert!(save_as_mp4(&empty, &[], &to, |_| true).is_err());
        assert_eq!(fs::read(&to).unwrap(), b"an older one");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 3, "no half file is left");
    }
}
