//! Reads a recording and turns it into pictures or sound, on a thread of its own.

use std::{
    io,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, TryRecvError, channel},
    thread,
    time::{Duration, Instant},
};

use rw_media::{
    Frame, H264Decoder, jpeg,
    voice::{Open, RATE, Speaker},
};
use rw_record::{
    Film, FilmError, FilmFile, PasswordLock, PictureFolder, RecordingKey, Sound, is_picture_name,
};
use slint::{Rgba8Pixel, SharedPixelBuffer};

use super::voices::{self, Waves};

pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// Larger pictures than this aren't from a screen.
const MOST_PIXELS: u32 = 16_384 * 8_192;
/// If the pictures can't keep up, one is still shown this often.
const PATIENCE: Duration = Duration::from_millis(200);

/// What the window hears from the thread.
pub enum News {
    Opened(Contents),
    /// It needs its password, or got a wrong one.
    Locked {
        was_wrong: bool,
    },
    Failed(String),
    Picture(Pixels),
    /// This key opened it. It is good for others as well.
    Unlocked(RecordingKey),
    /// Some of it can't be read.
    Damaged,
    /// It can't be heard on this PC, and why.
    Silent(String),
}

/// What there is to see.
#[derive(Clone, Debug, PartialEq)]
pub struct Contents {
    /// When each picture is due, in milliseconds after the first. In a conversation, when
    /// somebody speaks.
    pub times: Vec<u64>,
    pub length: u64,
    /// In milliseconds since 1970, if the file says so.
    pub began: Option<i64>,
    pub title: String,
    /// How loud a conversation is. `None` if there are pictures.
    pub waves: Option<Waves>,
}

pub enum Wish {
    Show(usize),
    /// Plays the sound from this millisecond on, or nothing. A conversation that plays
    /// already goes on unless it is somewhere else.
    Hear(Option<u64>),
    Unlock(String),
}

/// The way to the thread. It ends when this is dropped.
pub struct Reel(Sender<Wish>);

impl Reel {
    pub fn open(
        path: PathBuf,
        keys: Vec<RecordingKey>,
        speaker: Open<dyn Speaker>,
        tell: impl Fn(News) + Send + 'static,
    ) -> io::Result<Self> {
        let (wishes, inbox) = channel();
        thread::Builder::new()
            .name("rw-player".into())
            .spawn(move || run((&path, &keys), &speaker, &inbox, &tell))?;
        Ok(Self(wishes))
    }

    pub fn show(&self, index: usize) {
        let _ = self.0.send(Wish::Show(index));
    }

    pub fn hear(&self, at: Option<u64>) {
        let _ = self.0.send(Wish::Hear(at));
    }

    pub fn unlock(&self, password: &str) {
        let _ = self.0.send(Wish::Unlock(password.to_owned()));
    }
}

fn run(
    (path, keys): (&Path, &[RecordingKey]),
    speaker: &Open<dyn Speaker>,
    inbox: &Receiver<Wish>,
    tell: &dyn Fn(News),
) {
    let source = match Source::open(path, keys) {
        Ok(source) => source,
        Err(FilmError::Locked(lock)) => match unlock(path, &lock, inbox, tell) {
            Some(source) => source,
            None => return,
        },
        Err(error) => return tell(News::Failed(explain(&error))),
    };
    match source {
        Source::Voices(mut sound) => {
            let contents = match voices::look_through(&mut sound) {
                Ok(contents) => contents,
                Err(error) => return tell(News::Failed(explain(&error))),
            };
            if contents.times.is_empty() {
                return tell(News::Failed("Nobody has said anything in it yet.".into()));
            }
            tell(News::Opened(contents));
            voices::play(&mut sound, speaker, inbox, tell);
        }
        Source::Pictures(mut source) => {
            let contents = source.contents();
            if contents.times.is_empty() {
                return tell(News::Failed("There are no pictures in it yet.".into()));
            }
            tell(News::Opened(contents));
            play(&mut source, inbox, tell);
        }
    }
}

/// Asks for the password until it fits. `None` if the window is gone or the file can't
/// be read.
fn unlock(
    path: &Path,
    lock: &PasswordLock,
    inbox: &Receiver<Wish>,
    tell: &dyn Fn(News),
) -> Option<Source> {
    tell(News::Locked { was_wrong: false });
    loop {
        let Wish::Unlock(password) = inbox.recv().ok()? else { continue };
        let Some(key) = lock.open(&password) else {
            tell(News::Locked { was_wrong: true });
            continue;
        };
        match Source::open(path, std::slice::from_ref(&key)) {
            Ok(source) => {
                tell(News::Unlocked(key));
                return Some(source);
            }
            Err(error) => {
                tell(News::Failed(explain(&error)));
                return None;
            }
        }
    }
}

fn play(source: &mut Pictures, inbox: &Receiver<Wish>, tell: &dyn Fn(News)) {
    let mut wanted = None;
    let mut told_damage = false;
    let mut shown = Instant::now();
    loop {
        // Only the latest wish counts.
        loop {
            let wish = match wanted {
                None => inbox.recv().map_err(|_| TryRecvError::Disconnected),
                Some(_) => inbox.try_recv(),
            };
            match wish {
                Ok(Wish::Show(index)) => {
                    if wanted.replace(index).is_none() {
                        // Pictures on the way are only for those who have to wait.
                        shown = Instant::now();
                    }
                }
                Ok(Wish::Unlock(_) | Wish::Hear(_)) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        let Some(target) = wanted else { continue };
        match source.go_towards(target) {
            Ok(step) => {
                let is_there = step.is_there;
                if is_there || shown.elapsed() >= PATIENCE {
                    if let Some(frame) = step.frame {
                        let mut pixels = Pixels::new(frame.width, frame.height);
                        frame.write_rgba(pixels.make_mut_bytes());
                        tell(News::Picture(pixels));
                    }
                    shown = Instant::now();
                }
                if is_there {
                    wanted = None;
                }
            }
            Err(error) => {
                tracing::warn!(%error, target, "a recorded picture can't be shown");
                if !std::mem::replace(&mut told_damage, true) {
                    tell(News::Damaged);
                }
                wanted = None;
            }
        }
    }
}

/// One picture on the way to the one that is wanted.
struct Step {
    frame: Option<Frame>,
    is_there: bool,
}

enum Source {
    Voices(Sound<FilmFile>),
    Pictures(Pictures),
}

enum Pictures {
    Film(Box<FilmSource>),
    Folder(PictureFolder),
}

struct FilmSource {
    film: Film<FilmFile>,
    decoder: Option<H264Decoder>,
    /// The picture that the decoder gave last.
    current: Option<usize>,
}

impl Source {
    fn open(path: &Path, keys: &[RecordingKey]) -> Result<Self, FilmError> {
        // Somebody who picks one of many pictures wants to see them all.
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let folder = path.parent().filter(|_| is_picture_name(&name));
        if let Some(folder) = folder.or(path.is_dir().then_some(path)) {
            return Ok(Self::Pictures(Pictures::Folder(PictureFolder::open(folder)?)));
        }
        // An encrypted file doesn't tell from outside what is in it.
        match Sound::open_path(path, keys) {
            Ok(sound) if sound.rate() == RATE => return Ok(Self::Voices(sound)),
            Err(FilmError::Locked(lock)) => return Err(FilmError::Locked(lock)),
            _ => {}
        }
        let film = Film::open_path(path, keys)?;
        let film = FilmSource { film, decoder: None, current: None };
        Ok(Self::Pictures(Pictures::Film(Box::new(film))))
    }
}

impl Pictures {
    fn contents(&self) -> Contents {
        match self {
            Self::Film(source) => {
                let header = source.film.header();
                Contents {
                    times: source.film.pictures().iter().map(|picture| picture.time).collect(),
                    length: source.film.length(),
                    began: (header.began > 0).then_some(header.began),
                    title: header.title.clone(),
                    waves: None,
                }
            }
            Self::Folder(pictures) => {
                let times: Vec<u64> = pictures.times().collect();
                let length = times.last().map_or(0, |last| last + 1000);
                Contents { times, length, began: None, title: String::new(), waves: None }
            }
        }
    }

    fn go_towards(&mut self, target: usize) -> Result<Step, FilmError> {
        match self {
            Self::Film(source) => source.go_towards(target),
            Self::Folder(pictures) => {
                let frame = jpeg::decode(&pictures.read(target)?, MOST_PIXELS);
                let frame = frame.map_err(|_| FilmError::Damaged)?;
                Ok(Step { frame: Some(frame), is_there: true })
            }
        }
    }
}

impl FilmSource {
    /// Decodes one picture. Each one builds on those before it, back to a key frame.
    fn go_towards(&mut self, target: usize) -> Result<Step, FilmError> {
        let pictures = self.film.pictures();
        let target = target.min(pictures.len().saturating_sub(1));
        if self.current == Some(target) {
            return Ok(Step { frame: None, is_there: true });
        }
        let before = pictures.get(..=target).ok_or(FilmError::Damaged)?;
        let key = before.iter().rposition(|picture| picture.is_key).ok_or(FilmError::Damaged)?;
        let next = match self.current {
            Some(current) if current < target && current + 1 >= key => current + 1,
            _ => key,
        };
        // If it goes wrong, the next try has to start at a key frame.
        self.current = None;
        let data = self.film.read(next)?;
        let failed = |error| FilmError::File(io::Error::other(error));
        let (width, height) = (self.film.header().width, self.film.header().height);
        let mut decoder = match self.decoder.take() {
            Some(decoder) => decoder,
            None => H264Decoder::new(width, height).map_err(failed)?,
        };
        let frame = decoder.decode(&data).map_err(failed)?.ok_or(FilmError::Damaged)?;
        self.decoder = Some(decoder);
        self.current = Some(next);
        Ok(Step { frame: Some(frame), is_there: next == target })
    }
}

/// Why a recording can't be opened, as a sentence.
fn explain(error: &FilmError) -> String {
    let reason = match error {
        FilmError::File(error) if error.kind() == io::ErrorKind::NotFound => {
            "The file isn't there any more, or its folder can't be reached".to_owned()
        }
        FilmError::File(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            "You aren't allowed to read this file".to_owned()
        }
        error => crate::app::capital(&error.to_string()),
    };
    format!("{}.", reason.trim_end_matches('.'))
}

#[cfg(test)]
mod tests {
    use std::{
        fs::File,
        sync::{Arc, mpsc::RecvTimeoutError},
    };

    use rw_media::{
        H264Encoder, TestPattern,
        h264::probe,
        voice::{Listener, SAMPLES, SoundError, Tone, pitch},
    };
    use rw_proto::MediaPayload;
    use rw_record::{FilmWriter, Header, Kind, Parameters, SoundWriter, picture_name};

    use super::*;

    const SIZE: (u32, u32) = (320, 180);

    /// Thirty pictures, half a second apart, with a key frame at every tenth.
    fn film(path: &Path, key: Option<&RecordingKey>) {
        let mut encoder = H264Encoder::for_recording(70);
        let pattern = TestPattern::new(4, SIZE.0, SIZE.1);
        let mut writer = None;
        for step in 0..30_u64 {
            let payload = encoder.encode(&pattern.frame_at(step), step % 10 == 0);
            let Ok(Some(MediaPayload::H264 { key: is_key, data })) = payload else { panic!() };
            let writer = writer.get_or_insert_with(|| {
                let file = File::options().read(true).write(true).create_new(true).open(path);
                let header = Header {
                    width: SIZE.0,
                    height: SIZE.1,
                    parameters: Parameters::find(&data).unwrap(),
                    began: 1_789_373_700_000,
                    title: "Amira Khan (akhan)".into(),
                };
                let file = FilmFile::create(file.unwrap(), key).unwrap();
                FilmWriter::new(Kind::Mp4, file, header).unwrap()
            });
            writer.add(step * 500, is_key, &data).unwrap();
        }
        writer.unwrap().finish(15_000).unwrap();
    }

    struct Watcher {
        reel: Reel,
        news: Receiver<News>,
    }

    impl Watcher {
        fn new(path: &Path, keys: Vec<RecordingKey>) -> Self {
            Self::with_speaker(path, keys, Arc::new(|| Err(SoundError::NoSpeaker)))
        }

        fn with_speaker(path: &Path, keys: Vec<RecordingKey>, speaker: Open<dyn Speaker>) -> Self {
            let (tell, news) = channel();
            let reel = Reel::open(path.to_owned(), keys, speaker, move |news| {
                let _ = tell.send(news);
            });
            Self { reel: reel.unwrap(), news }
        }

        fn next(&self) -> News {
            self.news.recv_timeout(Duration::from_secs(60)).expect("some news")
        }

        fn opened(&self) -> Contents {
            match self.next() {
                News::Opened(contents) => contents,
                News::Failed(reason) => panic!("{reason}"),
                _ => panic!("something else came first"),
            }
        }

        /// Asks for a picture, and waits until it's there. On a slow PC, some of those on
        /// the way to it come first.
        fn sees(&self, index: usize) {
            self.reel.show(index);
            loop {
                match self.next() {
                    News::Picture(pixels) if shows(&pixels, index as u64) => return,
                    News::Picture(_) => {}
                    _ => panic!("no picture"),
                }
            }
        }
    }

    /// Whether it is this picture of the pattern, apart from what video leaves out.
    fn shows(pixels: &Pixels, step: u64) -> bool {
        let mut wanted = vec![0; pixels.as_bytes().len()];
        TestPattern::new(4, SIZE.0, SIZE.1).frame_at(step).write_rgba(&mut wanted);
        let pairs = pixels.as_bytes().iter().zip(&wanted);
        let differences = pairs.map(|(a, b)| u64::from(a.abs_diff(*b))).sum::<u64>();
        differences / (wanted.len() as u64) < 6
    }

    #[test]
    fn any_place_of_a_film_can_be_shown() {
        if !probe().encode || !probe().decode {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("film.mp4");
        film(&path, None);
        let watcher = Watcher::new(&path, Vec::new());
        let contents = watcher.opened();
        assert_eq!((contents.times.len(), contents.length), (30, 15_000));
        assert_eq!(contents.began, Some(1_789_373_700_000));
        assert_eq!(contents.title, "Amira Khan (akhan)");
        // Forwards, far ahead, back, and one after the other.
        for index in [0, 5, 27, 3, 4, 5, 29] {
            watcher.sees(index);
        }
        // Asking for what is there already changes nothing.
        watcher.reel.show(29);
        let nothing = watcher.news.recv_timeout(Duration::from_millis(200));
        assert!(matches!(nothing, Err(RecvTimeoutError::Timeout)));
    }

    #[test]
    fn an_encrypted_film_waits_for_its_password() {
        if !probe().encode || !probe().decode {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("film.rwrec");
        let key = RecordingKey::new("blue whale 7").unwrap();
        film(&path, Some(&key));
        let watcher = Watcher::new(&path, Vec::new());
        assert!(matches!(watcher.next(), News::Locked { was_wrong: false }));
        // A window that asks for pictures too early does no harm.
        watcher.reel.show(3);
        watcher.reel.unlock("blue whale 8");
        assert!(matches!(watcher.next(), News::Locked { was_wrong: true }));
        watcher.reel.unlock("blue whale 7");
        let News::Unlocked(found) = watcher.next() else { panic!("it is still locked") };
        assert_eq!(watcher.opened().times.len(), 30);
        watcher.sees(12);
        // With the key, nobody is asked.
        assert_eq!(Watcher::new(&path, vec![found]).opened().times.len(), 30);
    }

    #[test]
    fn a_folder_of_pictures_is_shown_like_a_film() {
        let folder = tempfile::tempdir().unwrap();
        let pattern = TestPattern::new(4, SIZE.0, SIZE.1);
        for step in 0..3 {
            let name = picture_name(step + 1, (10, 15, step as i8 * 2));
            let picture = jpeg::encode(&pattern.frame_at(step as u64), 90).unwrap();
            std::fs::write(folder.path().join(name), picture).unwrap();
        }
        let one = folder.path().join(picture_name(2, (10, 15, 2)));
        for path in [folder.path(), &one] {
            let watcher = Watcher::new(path, Vec::new());
            assert_eq!(watcher.opened().times, [0, 2000, 4000]);
            watcher.sees(2);
        }
    }

    /// The teacher speaks for two seconds, nobody does for eight, and then the student does
    /// for two.
    fn conversation(path: &Path, key: Option<&RecordingKey>) {
        let file = File::options().read(true).write(true).create_new(true).open(path).unwrap();
        let file = FilmFile::create(file, key).unwrap();
        let mut writer = SoundWriter::new(file, RATE, "Amira Khan").unwrap();
        for at in 0..300 {
            let teacher = Tone::moment(700, at, if at < 50 { 0.3 } else { 0.0 });
            let student = Tone::moment(300, at, if at >= 250 { 0.3 } else { 0.0 });
            let pairs: Vec<_> = (0..SAMPLES).map(|it| [teacher[it], student[it]]).collect();
            writer.add(&pairs).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn a_conversation_is_heard_from_any_place() {
        let folder = tempfile::tempdir().unwrap();
        let key = RecordingKey::new("blue whale 7").unwrap();
        for (name, key) in [("talk.wav", None), ("talk.rwrec", Some(key))] {
            let path = folder.path().join(name);
            conversation(&path, key.as_ref());
            let (say, heard) = channel();
            let speaker: Open<dyn Speaker> = Arc::new(move || {
                let say = say.clone();
                Ok(Box::new(Listener::new(
                    || 60,
                    move |moment| {
                        let _ = say.send(pitch(moment));
                    },
                )))
            });
            let watcher = Watcher::with_speaker(&path, key.into_iter().collect(), speaker);
            let contents = watcher.opened();
            assert_eq!((contents.length, contents.title.as_str()), (12_000, "Amira Khan"));
            assert_eq!((contents.times[0], contents.times[1]), (0, 40), "it begins at once");
            let gap = contents.times.windows(2).find(|two| two[1] - two[0] > 1000).unwrap();
            assert_eq!(gap, [1960 - 200, 10_000 - 200]);
            let [teacher, student] = contents.waves.unwrap();
            let loud = |wave: &[f32]| wave.iter().filter(|bar| **bar > 0.2).count();
            assert!((25..=28).contains(&loud(&teacher)) && teacher[0] > 0.2, "{teacher:?}");
            assert!((25..=28).contains(&loud(&student)) && student[159] > 0.2, "{student:?}");

            let is_near = |heard: Option<u32>, wanted: u32| {
                heard.is_some_and(|heard| heard.abs_diff(wanted) * 15 < wanted)
            };
            let wait_for = |what: &dyn Fn(Option<u32>) -> bool| {
                let limit = Duration::from_secs(20);
                while !what(heard.recv_timeout(limit).expect("some sound")) {}
            };
            watcher.reel.hear(Some(0));
            wait_for(&|heard| is_near(heard, 700));
            watcher.reel.hear(Some(5000));
            wait_for(&|heard| heard.is_none());
            watcher.reel.hear(Some(10_500));
            wait_for(&|heard| is_near(heard, 300));
            watcher.reel.hear(None);
            // What is on its way already may still come.
            while heard.recv_timeout(Duration::from_millis(400)).is_ok() {}
        }
    }

    #[test]
    fn a_pc_without_loudspeakers_says_so_once() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("talk.wav");
        conversation(&path, None);
        let watcher = Watcher::new(&path, Vec::new());
        watcher.opened();
        watcher.reel.hear(Some(0));
        let News::Silent(reason) = watcher.next() else { panic!("nobody said why") };
        assert_eq!(reason, SoundError::NoSpeaker.to_string());
        watcher.reel.hear(Some(40));
        let more = watcher.news.recv_timeout(Duration::from_millis(1500));
        assert!(matches!(more, Err(RecvTimeoutError::Timeout)));
    }

    #[test]
    fn what_cannot_be_opened_is_explained() {
        let folder = tempfile::tempdir().unwrap();
        let text = folder.path().join("notes.mp4");
        std::fs::write(&text, "these are only notes").unwrap();
        for (path, reason) in [
            (folder.path().join("gone.mp4"), "isn't there any more"),
            (text, "isn't a recording"),
            (folder.path().to_owned(), "no pictures"),
        ] {
            // The text file isn't a picture, so the folder is empty.
            let News::Failed(told) = Watcher::new(&path, Vec::new()).next() else { panic!() };
            assert!(told.contains(reason), "{told}");
        }
    }
}
