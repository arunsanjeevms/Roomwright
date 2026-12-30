//! Conversations as WAV files: the teacher on the left, the student on the right.
//!
//! Every PC and phone plays them. The samples are the last thing in the file, so one
//! that nobody got to finish still holds everything up to that moment.

use std::io::{self, SeekFrom};

use crate::{FilmError, Store, bytes::read_at};

/// Both voices at one moment.
pub type Pair = [i16; 2];

const PAIR: u64 = 4;
const PCM: u16 = 1;
/// The header can't count further than this.
const MOST: u64 = u32::MAX as u64;
/// More than this in front of the samples isn't one of our files.
const LONGEST_START: u64 = 1 << 20;

/// Puts a conversation into a file. Without [`finish`](Self::finish), it can still be
/// opened and finished later.
pub struct SoundWriter<S> {
    out: S,
    rate: u32,
    /// Where the samples begin.
    start: u64,
    pairs: u64,
}

impl<S: Store> SoundWriter<S> {
    /// Starts in an empty file. `rate` is the number of samples a second.
    pub fn new(mut out: S, rate: u32, title: &str) -> io::Result<Self> {
        let mut head = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        head.extend(16u32.to_le_bytes());
        head.extend(PCM.to_le_bytes());
        head.extend(2u16.to_le_bytes());
        head.extend(rate.to_le_bytes());
        head.extend((rate * PAIR as u32).to_le_bytes());
        head.extend((PAIR as u16).to_le_bytes());
        head.extend(16u16.to_le_bytes());
        // Players show it, and expect it to end in a zero and to have an even length.
        let mut title = title.as_bytes().to_vec();
        title.resize((title.len() + 1).next_multiple_of(2), 0);
        head.extend(b"LIST");
        head.extend((title.len() as u32 + 12).to_le_bytes());
        head.extend(b"INFOINAM");
        head.extend((title.len() as u32).to_le_bytes());
        head.extend(title);
        head.extend(b"data\0\0\0\0");
        out.write_all(&head)?;
        let mut writer = Self { out, rate, start: head.len() as u64, pairs: 0 };
        writer.flush()?;
        Ok(writer)
    }

    pub fn add(&mut self, sound: &[Pair]) -> io::Result<()> {
        if self.length() + sound.len() as u64 * PAIR > MOST {
            return Err(io::Error::other("this recording can't get any longer"));
        }
        let bytes: Vec<u8> = sound.iter().flatten().flat_map(|it| it.to_le_bytes()).collect();
        self.out.write_all(&bytes)?;
        self.pairs += sound.len() as u64;
        Ok(())
    }

    /// Makes sure that whoever opens the file now finds everything.
    pub fn flush(&mut self) -> io::Result<()> {
        let samples = (self.pairs * PAIR) as u32;
        self.out.seek(SeekFrom::Start(4))?;
        self.out.write_all(&(self.length() as u32 - 8).to_le_bytes())?;
        self.out.seek(SeekFrom::Start(self.start - 4))?;
        self.out.write_all(&samples.to_le_bytes())?;
        self.out.seek(SeekFrom::Start(self.length()))?;
        self.out.flush()
    }

    /// Bytes so far.
    pub fn length(&self) -> u64 {
        self.start + self.pairs * PAIR
    }

    /// How long it is so far, in milliseconds.
    pub fn time(&self) -> u64 {
        self.pairs * 1000 / u64::from(self.rate)
    }

    pub fn finish(mut self) -> io::Result<S> {
        self.flush()?;
        Ok(self.out)
    }
}

/// A conversation to listen to.
pub struct Sound<S> {
    source: S,
    title: String,
    rate: u32,
    start: u64,
    pairs: u64,
    is_finished: bool,
}

impl<S: Store> Sound<S> {
    pub fn open(mut source: S) -> Result<Self, FilmError> {
        let size = source.seek(SeekFrom::End(0))?;
        let head = read_at(&mut source, 0, 12)?.ok_or(FilmError::Damaged)?;
        if !Self::is_one(&head) {
            return Err(FilmError::Damaged);
        }
        let (mut rate, mut title, mut at) = (None, String::new(), 12);
        while at < LONGEST_START {
            let part = read_at(&mut source, at, 8)?.ok_or(FilmError::Damaged)?;
            let length = u32::from_le_bytes([part[4], part[5], part[6], part[7]]);
            at += 8;
            if &part[..4] == b"data" {
                let pairs = (size - at) / PAIR;
                let rate = rate.filter(|rate| *rate > 0).ok_or(FilmError::Damaged)?;
                let is_finished = u64::from(length) == pairs * PAIR;
                return Ok(Self { source, title, rate, start: at, pairs, is_finished });
            }
            if u64::from(length) > LONGEST_START {
                return Err(FilmError::Damaged);
            }
            let body = read_at(&mut source, at, length.into())?.ok_or(FilmError::Damaged)?;
            match &part[..4] {
                b"fmt " => rate = Self::rate_of(&body),
                b"LIST" => {
                    let name = body.strip_prefix(b"INFOINAM").and_then(|name| name.get(4..));
                    let name = name.unwrap_or_default().split(|byte| *byte == 0).next();
                    title = String::from_utf8_lossy(name.unwrap_or_default()).into_owned();
                }
                _ => {}
            }
            at += u64::from(length).next_multiple_of(2);
        }
        Err(FilmError::Damaged)
    }

    fn is_one(head: &[u8]) -> bool {
        head.starts_with(b"RIFF") && head.ends_with(b"WAVE")
    }

    /// The samples a second, if the format is the one we write.
    fn rate_of(format: &[u8]) -> Option<u32> {
        let number = |at: usize| Some(u16::from_le_bytes([*format.get(at)?, *format.get(at + 1)?]));
        let is_ours = (number(0)?, number(2)?, number(14)?) == (PCM, 2, 16);
        is_ours.then_some(u32::from(number(4)?) | u32::from(number(6)?) << 16)
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    /// Samples a second.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// How many moments there are.
    pub fn pairs(&self) -> u64 {
        self.pairs
    }

    /// How long it takes, in milliseconds.
    pub fn length(&self) -> u64 {
        self.pairs * 1000 / u64::from(self.rate)
    }

    pub fn is_finished(&self) -> bool {
        self.is_finished
    }

    /// Up to `count` moments from this one on. There are fewer only at the end.
    pub fn read(&mut self, from: u64, count: usize) -> Result<Vec<Pair>, FilmError> {
        let from = from.min(self.pairs);
        let count = (count as u64).min(self.pairs - from);
        if count == 0 {
            return Ok(Vec::new());
        }
        let bytes = read_at(&mut self.source, self.start + from * PAIR, count * PAIR)?;
        let bytes = bytes.ok_or(FilmError::Damaged)?;
        let pairs = bytes.as_chunks::<4>().0.iter();
        Ok(pairs.map(|it| [[it[0], it[1]], [it[2], it[3]]].map(i16::from_le_bytes)).collect())
    }

    /// Finishes a file that was interrupted. Says how long it is and how many bytes it
    /// has.
    pub fn finish(mut self) -> Result<(u64, u64), FilmError> {
        let length = self.length();
        let end = self.start + self.pairs * PAIR;
        if !self.is_finished {
            self.source.cut(end)?;
            let Self { source, rate, start, pairs, .. } = self;
            SoundWriter { out: source, rate, start, pairs }.flush()?;
        }
        Ok((length, end))
    }

    /// Puts the same conversation into another file, for example without encryption.
    /// `progress` gets how much is done, from 0 to 1, and says whether to go on.
    pub fn copy_to<T: Store>(
        &mut self,
        out: T,
        mut progress: impl FnMut(f32) -> bool,
    ) -> Result<Option<T>, FilmError> {
        const STEP: usize = 1 << 18;
        let mut writer = SoundWriter::new(out, self.rate, &self.title)?;
        let mut done = 0;
        while done < self.pairs {
            let next = self.read(done, STEP)?;
            done += next.len() as u64;
            writer.add(&next)?;
            if !progress(done as f32 / self.pairs as f32) {
                return Ok(None);
            }
        }
        Ok(Some(writer.finish()?))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use super::*;

    const RATE: u32 = 16_000;

    fn talk(pairs: usize) -> Vec<Pair> {
        (0..pairs).map(|at| [at as i16, -(at as i16)]).collect()
    }

    fn written(pairs: usize) -> Cursor<Vec<u8>> {
        let title = "Priya Nair";
        let mut writer = SoundWriter::new(Cursor::new(Vec::new()), RATE, title).unwrap();
        for part in talk(pairs).chunks(640) {
            writer.add(part).unwrap();
        }
        let length = writer.length();
        let file = writer.finish().unwrap();
        assert_eq!(file.get_ref().len() as u64, length);
        file
    }

    #[test]
    fn both_voices_come_back_as_they_were() {
        let mut sound = Sound::open(written(24_000)).unwrap();
        assert_eq!((sound.title(), sound.rate(), sound.length()), ("Priya Nair", RATE, 1500));
        assert!(sound.is_finished());
        assert_eq!(sound.read(0, 24_000).unwrap(), talk(24_000));
        assert_eq!(sound.read(23_990, 640).unwrap(), talk(24_000)[23_990..]);
        assert!(sound.read(90_000, 640).unwrap().is_empty());
        let copy = sound.copy_to(Cursor::new(Vec::new()), |_| true).unwrap().unwrap();
        assert_eq!(copy.into_inner(), written(24_000).into_inner());
    }

    #[test]
    fn the_file_is_what_other_programs_expect() {
        let bytes = written(8).into_inner();
        let number = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((&bytes[..4], &bytes[8..16]), (&b"RIFF"[..], &b"WAVEfmt "[..]));
        assert_eq!(number(4) as usize, bytes.len() - 8);
        assert_eq!((number(24), number(28)), (RATE, RATE * 4));
        let data = bytes.windows(4).position(|it| it == b"data").unwrap();
        assert_eq!((data % 2, number(data + 4)), (0, 32));
        assert_eq!(data + 8 + 32, bytes.len());
    }

    #[test]
    fn what_was_interrupted_is_finished_later() {
        let mut writer = SoundWriter::new(Cursor::new(Vec::new()), RATE, "").unwrap();
        writer.add(&talk(16_000)).unwrap();
        // The PC was switched off in the middle of a sample.
        let mut bytes = writer.out.into_inner();
        bytes.extend([1, 2]);
        let sound = Sound::open(Cursor::new(bytes.clone())).unwrap();
        assert!(!sound.is_finished() && sound.length() == 1000);
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&bytes).unwrap();
        let (length, size) = Sound::open(file.try_clone().unwrap()).unwrap().finish().unwrap();
        assert_eq!((length, size), (1000, bytes.len() as u64 - 2));
        assert_eq!(file.metadata().unwrap().len(), size);
        let mut again = Sound::open(file).unwrap();
        assert!(again.is_finished());
        assert_eq!(again.read(0, 16_000).unwrap(), talk(16_000));
    }

    #[test]
    fn a_copy_that_was_stopped_is_no_copy() {
        let mut sound = Sound::open(written(1000)).unwrap();
        assert!(sound.copy_to(Cursor::new(Vec::new()), |_| false).unwrap().is_none());
    }

    #[test]
    fn other_files_are_refused() {
        let whole = written(100).into_inner();
        for length in [0, 7, 11, 20, 40] {
            assert!(Sound::open(Cursor::new(whole[..length].to_vec())).is_err(), "{length}");
        }
        let mut other = whole.clone();
        // One voice only.
        other[22] = 1;
        assert!(Sound::open(Cursor::new(other)).is_err());
        let mut endless = whole;
        endless[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Sound::open(Cursor::new(endless)).is_err());
    }
}
