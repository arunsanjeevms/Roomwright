use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

use crate::{
    Contents, FilmError, Header, Picture, RecordingKey, Sound, Store, Vault, avc,
    bytes::read_at,
    mkv::{self, MkvWriter},
    mp4::{self, Mp4Writer},
    vault::Opened,
};

/// Larger pictures are damaged. A screen never needs that much.
const MOST_PICTURE: u32 = 64 * 1024 * 1024;
/// How long the last picture lasts in a film that wasn't finished.
const LAST: u64 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Mp4,
    Mkv,
}

enum Writer<S> {
    Mp4(Mp4Writer<S>),
    Mkv(MkvWriter<S>),
}

/// Puts pictures into a file. Without [`finish`](Self::finish), the file can still be
/// played and finished later.
pub struct FilmWriter<S> {
    writer: Writer<S>,
    last: Option<u64>,
}

impl<S: Store> FilmWriter<S> {
    /// Starts a film in an empty file.
    pub fn new(kind: Kind, out: S, header: Header) -> io::Result<Self> {
        let writer = match kind {
            Kind::Mp4 => Writer::Mp4(Mp4Writer::new(out, header)?),
            Kind::Mkv => Writer::Mkv(MkvWriter::new(out, &header)?),
        };
        Ok(Self { writer, last: None })
    }

    /// Adds a picture that is due `time` milliseconds after the start. The first one has
    /// to be a key frame. It is a piece of a stream, as encoders give it.
    pub fn add(&mut self, time: u64, is_key: bool, stream: &[u8]) -> io::Result<()> {
        // Two pictures can't be due at the same time.
        let time = self.last.map_or(time, |last| time.max(last + 1));
        let data = avc::to_file(stream);
        match &mut self.writer {
            Writer::Mp4(writer) => writer.add(time, is_key, &data),
            Writer::Mkv(writer) => writer.add(time, is_key, &data),
        }?;
        self.last = Some(time);
        Ok(())
    }

    /// Makes sure that whoever opens the file now finds every picture.
    pub fn flush(&mut self) -> io::Result<()> {
        match &mut self.writer {
            Writer::Mp4(writer) => writer.flush(),
            Writer::Mkv(writer) => writer.flush(),
        }
    }

    /// Bytes so far.
    pub fn length(&self) -> u64 {
        match &self.writer {
            Writer::Mp4(writer) => writer.length(),
            Writer::Mkv(writer) => writer.length(),
        }
    }

    /// `end` is when the last picture was over, in milliseconds after the start.
    pub fn finish(self, end: u64) -> io::Result<S> {
        let end = end.max(self.last.map_or(1, |last| last + 1));
        match self.writer {
            Writer::Mp4(writer) => writer.finish(end),
            Writer::Mkv(writer) => writer.finish(end),
        }
    }
}

/// Reads through a file in large steps, because most of what is asked for while looking
/// for the pictures is only a few bytes long.
struct Ahead<'a, S> {
    source: &'a mut S,
    /// Where the buffer begins in the file.
    start: u64,
    buffer: Vec<u8>,
    at: u64,
}

const STEP: usize = 64 * 1024;

impl<S: Read + Seek> Read for Ahead<'_, S> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let inside = |at: u64, start: u64, length: usize| {
            at.checked_sub(start).filter(|skip| *skip < length as u64).map(|skip| skip as usize)
        };
        if inside(self.at, self.start, self.buffer.len()).is_none() {
            self.source.seek(SeekFrom::Start(self.at))?;
            self.buffer.clear();
            self.start = self.at;
            self.source.by_ref().take(STEP as u64).read_to_end(&mut self.buffer)?;
        }
        let skip = inside(self.at, self.start, self.buffer.len()).unwrap_or(self.buffer.len());
        let count = (self.buffer.len() - skip).min(out.len());
        out[..count].copy_from_slice(&self.buffer[skip..skip + count]);
        self.at += count as u64;
        Ok(count)
    }
}

impl<S: Read + Seek> Seek for Ahead<'_, S> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.at = match to {
            SeekFrom::Start(at) => at,
            other => self.source.seek(other)?,
        };
        Ok(self.at)
    }
}

/// A film to look at.
pub struct Film<S> {
    source: S,
    kind: Kind,
    contents: Contents,
}

impl<S: Store> Film<S> {
    pub fn open(mut source: S) -> Result<Self, FilmError> {
        source.seek(SeekFrom::Start(0))?;
        let start = read_at(&mut source, 0, 8)?.ok_or(FilmError::Damaged)?;
        let mut ahead = Ahead { source: &mut source, start: 0, buffer: Vec::new(), at: 0 };
        let (kind, contents) = match start[..] {
            [0x1A, 0x45, 0xDF, 0xA3, ..] => (Kind::Mkv, mkv::read(&mut ahead)?),
            [_, _, _, _, b'f', b't', b'y', b'p'] => (Kind::Mp4, mp4::read(&mut ahead)?),
            _ => return Err(FilmError::Damaged),
        };
        Ok(Self { source, kind, contents })
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub fn header(&self) -> &Header {
        &self.contents.header
    }

    pub fn pictures(&self) -> &[Picture] {
        &self.contents.pictures
    }

    /// How long it takes, in milliseconds.
    pub fn length(&self) -> u64 {
        self.contents.end
    }

    pub fn is_finished(&self) -> bool {
        self.contents.is_finished
    }

    /// One picture the way a decoder reads it. Everything a decoder has to know comes
    /// with every key frame.
    pub fn read(&mut self, index: usize) -> Result<Vec<u8>, FilmError> {
        let picture = self.contents.pictures.get(index).ok_or(FilmError::Damaged)?;
        if picture.size > MOST_PICTURE {
            return Err(FilmError::Damaged);
        }
        let data = read_at(&mut self.source, picture.at, u64::from(picture.size))?;
        let stream = data.and_then(|data| avc::to_stream(&data)).ok_or(FilmError::Damaged)?;
        if picture.is_key {
            return Ok([self.contents.header.parameters.to_stream(), stream].concat());
        }
        Ok(stream)
    }

    /// Finishes a film that was interrupted. One that is finished stays as it is. Says
    /// how long it is and how many bytes it has.
    pub fn finish(self) -> Result<(u64, u64), FilmError> {
        let (mut source, end) = self.completed()?;
        Ok((end, source.seek(SeekFrom::End(0))?))
    }

    fn completed(mut self) -> Result<(S, u64), FilmError> {
        if self.contents.is_finished {
            return Ok((self.source, self.contents.end));
        }
        let end = self.contents.pictures.last().map_or(1, |last| last.time + LAST);
        self.source.cut(self.contents.used)?;
        let source = match self.kind {
            Kind::Mp4 => Mp4Writer::resume(self.source, self.contents)?.finish(end)?,
            Kind::Mkv => MkvWriter::resume(self.source, self.contents)?.finish(end)?,
        };
        Ok((source, end))
    }

    /// Puts the same film into another file, for example without encryption. `progress`
    /// gets how much is done, from 0 to 1, and says whether to go on.
    pub fn copy_to<T: Store>(
        &mut self,
        kind: Kind,
        out: T,
        mut progress: impl FnMut(f32) -> bool,
    ) -> Result<Option<T>, FilmError> {
        let mut writer = FilmWriter::new(kind, out, self.contents.header.clone())?;
        let count = self.contents.pictures.len();
        for index in 0..count {
            let Picture { time, is_key, .. } = self.contents.pictures[index];
            let stream = self.read(index)?;
            writer.add(time, is_key, &stream)?;
            if !progress((index + 1) as f32 / count as f32) {
                return Ok(None);
            }
        }
        Ok(Some(writer.finish(self.contents.end)?))
    }
}

/// A file with a recording in it, whether that is encrypted or not.
pub enum FilmFile {
    Open(File),
    Sealed(Box<Vault<File>>),
}

impl FilmFile {
    /// Takes over a new, empty file. With a key, only that key and its password open it.
    pub fn create(file: File, key: Option<&RecordingKey>) -> io::Result<Self> {
        Ok(match key {
            None => Self::Open(file),
            Some(key) => Self::Sealed(Box::new(Vault::create(file, key)?)),
        })
    }

    pub fn open(mut file: File, keys: &[RecordingKey]) -> Result<Self, FilmError> {
        if !Vault::is_one(&mut file)? {
            return Ok(Self::Open(file));
        }
        match Vault::open(file, keys)? {
            Opened::Vault(vault) => Ok(Self::Sealed(Box::new(vault))),
            Opened::Locked(lock) => Err(FilmError::Locked(lock)),
        }
    }

    pub fn is_sealed(&self) -> bool {
        matches!(self, Self::Sealed(_))
    }
}

impl Film<FilmFile> {
    /// Opens a film to look at it.
    pub fn open_path(path: &Path, keys: &[RecordingKey]) -> Result<Self, FilmError> {
        Self::open(FilmFile::open(File::open(path)?, keys)?)
    }
}

impl Sound<FilmFile> {
    /// Opens a conversation to listen to it.
    pub fn open_path(path: &Path, keys: &[RecordingKey]) -> Result<Self, FilmError> {
        Self::open(FilmFile::open(File::open(path)?, keys)?)
    }
}

impl Read for FilmFile {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Open(file) => file.read(out),
            Self::Sealed(vault) => vault.read(out),
        }
    }
}

impl Write for FilmFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Self::Open(file) => file.write(bytes),
            Self::Sealed(vault) => vault.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Open(file) => file.flush(),
            Self::Sealed(vault) => vault.flush(),
        }
    }
}

impl Seek for FilmFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        match self {
            Self::Open(file) => file.seek(to),
            Self::Sealed(vault) => vault.seek(to),
        }
    }
}

impl Store for FilmFile {
    fn cut(&mut self, length: u64) -> io::Result<()> {
        match self {
            Self::Open(file) => file.cut(length),
            Self::Sealed(vault) => vault.cut(length),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use proptest::prelude::*;

    use super::*;
    use crate::Parameters;

    const KINDS: [Kind; 2] = [Kind::Mp4, Kind::Mkv];

    /// Looks like H.264 from far enough away.
    fn packet(number: usize, is_key: bool) -> Vec<u8> {
        let mut stream = Vec::new();
        if is_key {
            stream.extend([0, 0, 0, 1, 0x67, 77, 0x40, 31, 9, 0, 0, 0, 1, 0x68, 0xEE]);
        }
        stream.extend([0, 0, 0, 1, if is_key { 0x65 } else { 0x41 }]);
        stream.extend((0..number * 37 % 900 + 1).map(|it| (it % 250) as u8 + 3));
        stream
    }

    fn header() -> Header {
        let parameters = Parameters::find(&packet(0, true)).unwrap();
        let title = "Zoë — LAB-04".into();
        Header { width: 1280, height: 720, parameters, began: 1_767_000_000_000, title }
    }

    const COUNT: usize = 25;

    fn time(number: usize) -> u64 {
        // One pause is longer than any cluster of a usual MKV file.
        number as u64 * 1000 + if number > 12 { 90_000 } else { 0 }
    }

    fn is_key(number: usize) -> bool {
        number.is_multiple_of(10)
    }

    fn started(kind: Kind) -> FilmWriter<Cursor<Vec<u8>>> {
        let mut writer = FilmWriter::new(kind, Cursor::default(), header()).unwrap();
        for number in 0..COUNT {
            writer.add(time(number), is_key(number), &packet(number, is_key(number))).unwrap();
        }
        writer
    }

    fn unfinished(kind: Kind) -> Vec<u8> {
        let mut writer = started(kind);
        writer.flush().unwrap();
        match writer.writer {
            Writer::Mp4(writer) => writer.into_inner(),
            Writer::Mkv(writer) => writer.into_inner(),
        }
        .into_inner()
    }

    fn finished(kind: Kind) -> Vec<u8> {
        started(kind).finish(time(COUNT - 1) + 700).unwrap().into_inner()
    }

    fn open(bytes: Vec<u8>) -> Film<Cursor<Vec<u8>>> {
        Film::open(Cursor::new(bytes)).unwrap()
    }

    fn check(film: &mut Film<Cursor<Vec<u8>>>, count: usize) {
        assert_eq!(film.header(), &header());
        assert_eq!(film.pictures().len(), count);
        for number in 0..count {
            let picture = film.pictures()[number];
            assert_eq!((picture.time, picture.is_key), (time(number), is_key(number)));
            assert_eq!(film.read(number).unwrap(), packet(number, is_key(number)));
        }
        assert!(film.read(count).is_err());
    }

    #[test]
    fn a_finished_film_has_all_its_pictures() {
        for kind in KINDS {
            let mut film = open(finished(kind));
            assert_eq!((film.kind(), film.is_finished()), (kind, true));
            assert_eq!(film.length(), time(COUNT - 1) + 700);
            check(&mut film, COUNT);
        }
    }

    #[test]
    fn a_film_can_be_watched_while_it_grows_and_finished_later() {
        for kind in KINDS {
            let mut film = open(unfinished(kind));
            assert_eq!((film.kind(), film.is_finished()), (kind, false));
            check(&mut film, COUNT);
            let (source, end) = film.completed().unwrap();
            assert_eq!(end, time(COUNT - 1) + LAST);
            let mut film = open(source.into_inner());
            assert!(film.is_finished());
            assert_eq!(film.length(), time(COUNT - 1) + LAST);
            check(&mut film, COUNT);
        }
    }

    /// The power can fail at any moment.
    #[test]
    fn wherever_a_film_is_cut_off_the_pictures_before_that_are_there() {
        for kind in KINDS {
            let whole = unfinished(kind);
            let ends: Vec<u64> = open(whole.clone())
                .pictures()
                .iter()
                .map(|picture| picture.at + u64::from(picture.size))
                .collect();
            for length in (ends[0]..whole.len() as u64).step_by(41) {
                let mut film = open(whole[..length as usize].to_vec());
                let count = ends.iter().filter(|end| **end <= length).count();
                check(&mut film, count);
                let (_, size) = film.finish().unwrap();
                assert!(size > 0);
            }
        }
    }

    #[test]
    fn one_kind_becomes_the_other() {
        for (from, to) in [(Kind::Mkv, Kind::Mp4), (Kind::Mp4, Kind::Mkv)] {
            let mut film = open(finished(from));
            let mut steps = Vec::new();
            let copy = film.copy_to(to, Cursor::default(), |done| {
                steps.push(done);
                true
            });
            let copy = copy.unwrap().unwrap().into_inner();
            assert_eq!(copy, finished(to));
            assert_eq!((steps.len(), steps.last()), (COUNT, Some(&1.0)));
            assert!(film.copy_to(to, Cursor::default(), |_| false).unwrap().is_none());
        }
    }

    #[test]
    fn pictures_that_come_together_follow_each_other() {
        let mut writer = FilmWriter::new(Kind::Mp4, Cursor::default(), header()).unwrap();
        for time in [0, 500, 500, 400, 900] {
            writer.add(time, true, &packet(1, true)).unwrap();
        }
        let film = open(writer.finish(0).unwrap().into_inner());
        let times: Vec<u64> = film.pictures().iter().map(|picture| picture.time).collect();
        assert_eq!((times, film.length()), (vec![0, 500, 501, 502, 900], 901));
    }

    #[test]
    fn an_encrypted_file_is_a_film_like_any_other() {
        let folder = tempfile::tempdir().unwrap();
        let key = RecordingKey::new("blue whale 7").unwrap();
        for (name, key) in [("open", None), ("sealed", Some(&key))] {
            let path = folder.path().join(name);
            let file = File::options().read(true).write(true).create_new(true).open(&path);
            let file = FilmFile::create(file.unwrap(), key).unwrap();
            let mut writer = FilmWriter::new(Kind::Mp4, file, header()).unwrap();
            for number in 0..COUNT {
                writer.add(time(number), is_key(number), &packet(number, is_key(number))).unwrap();
            }
            writer.finish(time(COUNT)).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            assert_eq!(bytes.windows(4).any(|it| it == b"moov"), key.is_none());
            let keys: Vec<RecordingKey> = key.into_iter().cloned().collect();
            let mut film = Film::open_path(&path, &keys).unwrap();
            assert_eq!(film.source.is_sealed(), key.is_some());
            assert_eq!(film.read(24).unwrap(), packet(24, false));
        }
        let sealed = folder.path().join("sealed");
        let Err(FilmError::Locked(lock)) = Film::open_path(&sealed, &[]) else {
            panic!("nobody may see it without the key");
        };
        let key = lock.open("blue whale 7").unwrap();
        assert_eq!(Film::open_path(&sealed, &[key]).unwrap().pictures().len(), COUNT);
    }

    #[test]
    fn other_files_are_no_films() {
        for bytes in [&b""[..], b"hello", b"a text that is long enough", &[0x1A, 0x45, 0xDF, 0xA3]]
        {
            let result = Film::open(Cursor::new(bytes.to_vec()));
            assert!(matches!(result, Err(FilmError::Damaged)), "{bytes:?}");
        }
    }

    proptest! {
        #[test]
        fn damaged_files_are_survived(
            which in 0usize..4,
            damage in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..12),
            cut in any::<prop::sample::Index>(),
        ) {
            let kind = KINDS[which % 2];
            let mut bytes = if which < 2 { finished(kind) } else { unfinished(kind) };
            // Most of a file is pictures, but it's the rest that needs care.
            let edges = 700.min(bytes.len());
            for (index, (place, value)) in damage.into_iter().enumerate() {
                let place = place.index(edges);
                let place = if index % 2 == 0 { place } else { bytes.len() - 1 - place };
                bytes[place] = value;
            }
            if which == 3 {
                bytes.truncate(cut.index(bytes.len()));
            }
            if let Ok(mut film) = Film::open(Cursor::new(bytes)) {
                for index in 0..film.pictures().len().min(40) {
                    let _ = film.read(index);
                }
                let _ = film.finish();
            }
        }
    }
}
