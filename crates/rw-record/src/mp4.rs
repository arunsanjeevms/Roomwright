//! MP4 files that can be played even if nobody got to finish them.
//!
//! While it grows, a file consists of fragments: every picture says for itself when it
//! is due. In the end a table of all pictures goes behind them, as in any other MP4
//! file, and the fragments disappear inside one large box of data. No picture moves.

use std::io::{self, Read, Seek, SeekFrom, Write};

use crate::{
    Contents, FilmError, Header, Picture,
    avc::Parameters,
    bytes::{Reader, read_at},
};

/// Media time counts milliseconds.
const SCALE: u32 = 1000;
/// Seconds from 1904, where MP4 starts to count, to 1970.
const EPOCH: i64 = 2_082_844_800;
const TRACK: u32 = 1;
/// No turning, no stretching.
const UPRIGHT: [u32; 9] = [0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000];
const KEY: u32 = 0x0200_0000;
const NOT_KEY: u32 = 0x0101_0000;
/// The boxes that describe a film are small. Whatever is larger is damaged.
const MOST_DESCRIPTION: u64 = 256 * 1024 * 1024;

pub(crate) struct Mp4Writer<W> {
    out: W,
    header: Header,
    /// Where the next byte goes.
    at: u64,
    /// The box that will take in all the fragments.
    room: u64,
    pictures: Vec<Picture>,
}

impl<W: Write + Seek> Mp4Writer<W> {
    pub fn new(mut out: W, header: Header) -> io::Result<Self> {
        let mut bytes = Vec::new();
        boxed(&mut bytes, b"ftyp", |out| {
            out.extend(b"isom");
            out.extend(0x200u32.to_be_bytes());
            out.extend(b"isomiso6avc1mp41");
        });
        let room = bytes.len() as u64;
        boxed(&mut bytes, b"free", |out| out.extend([0; 8]));
        movie(&mut bytes, &header, None);
        out.write_all(&bytes)?;
        Ok(Self { out, header, at: bytes.len() as u64, room, pictures: Vec::new() })
    }

    /// Goes on with a file that wasn't finished, right after its last picture.
    pub fn resume(mut out: W, contents: Contents) -> io::Result<Self> {
        out.seek(SeekFrom::Start(contents.used))?;
        let Contents { header, pictures, used: at, room, .. } = contents;
        Ok(Self { out, header, at, room, pictures })
    }

    pub fn add(&mut self, time: u64, is_key: bool, data: &[u8]) -> io::Result<()> {
        let size = u32::try_from(data.len()).map_err(|_| io::ErrorKind::FileTooLarge)?;
        // Only a guess, until the next picture is due.
        let lasts = self.pictures.last().map_or(SCALE, |last| (time - last.time) as u32);
        let mut bytes = Vec::with_capacity(128 + data.len());
        boxed(&mut bytes, b"moof", |out| {
            full(out, b"mfhd", 0, 0, |out| out.extend(number(self.pictures.len() + 1)));
            boxed(out, b"traf", |out| {
                // Places count from the start of this fragment.
                full(out, b"tfhd", 0, 0x02_0000, |out| out.extend(TRACK.to_be_bytes()));
                full(out, b"tfdt", 1, 0, |out| out.extend(time.to_be_bytes()));
                full(out, b"trun", 0, 0x701, |out| {
                    out.extend(1u32.to_be_bytes());
                    out.extend([0; 4]);
                    out.extend(lasts.to_be_bytes());
                    out.extend(size.to_be_bytes());
                    out.extend(if is_key { KEY } else { NOT_KEY }.to_be_bytes());
                });
            });
        });
        let start = bytes.len() + 8;
        let place = bytes.len() - 16;
        bytes[place..place + 4].copy_from_slice(&number(start));
        boxed(&mut bytes, b"mdat", |out| out.extend(data));
        self.out.write_all(&bytes)?;
        self.pictures.push(Picture { time, is_key, at: self.at + start as u64, size });
        self.at += bytes.len() as u64;
        Ok(())
    }

    /// `end` is when the last picture was over.
    pub fn finish(mut self, end: u64) -> io::Result<W> {
        let mut bytes = Vec::new();
        movie(&mut bytes, &self.header, Some((&self.pictures, end)));
        self.out.write_all(&bytes)?;
        self.out.flush()?;
        // Only now that the table is there, the fragments may disappear.
        let mut large = Vec::from(1u32.to_be_bytes());
        large.extend(b"mdat");
        large.extend((self.at - self.room).to_be_bytes());
        self.out.seek(SeekFrom::Start(self.room))?;
        self.out.write_all(&large)?;
        self.out.flush()?;
        Ok(self.out)
    }

    pub fn length(&self) -> u64 {
        self.at
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }

    #[cfg(test)]
    pub fn into_inner(self) -> W {
        self.out
    }
}

fn number(value: usize) -> [u8; 4] {
    u32::try_from(value).unwrap_or(u32::MAX).to_be_bytes()
}

/// Appends a box: its size, its kind and what `fill` puts into it.
fn boxed(out: &mut Vec<u8>, kind: &[u8; 4], fill: impl FnOnce(&mut Vec<u8>)) {
    let start = out.len();
    out.extend([0; 4]);
    out.extend(kind);
    fill(out);
    let size = number(out.len() - start);
    out[start..start + 4].copy_from_slice(&size);
}

/// A box with a version and flags.
fn full(
    out: &mut Vec<u8>,
    kind: &[u8; 4],
    version: u8,
    flags: u32,
    fill: impl FnOnce(&mut Vec<u8>),
) {
    boxed(out, kind, |out| {
        out.extend((u32::from(version) << 24 | flags).to_be_bytes());
        fill(out);
    });
}

fn numbers(out: &mut Vec<u8>, values: &[u32]) {
    out.extend(values.iter().flat_map(|value| value.to_be_bytes()));
}

/// Describes the film. While it still grows there are no pictures to list.
fn movie(out: &mut Vec<u8>, header: &Header, finished: Option<(&[Picture], u64)>) {
    let made = u32::try_from(header.began.div_euclid(1000) + EPOCH).unwrap_or(0);
    let length = finished.map_or(0, |(_, end)| u32::try_from(end).unwrap_or(u32::MAX));
    boxed(out, b"moov", |out| {
        full(out, b"mvhd", 0, 0, |out| {
            numbers(out, &[made, made, SCALE, length, 0x1_0000, 0x0100_0000, 0, 0]);
            numbers(out, &UPRIGHT);
            numbers(out, &[0, 0, 0, 0, 0, 0, TRACK + 1]);
        });
        boxed(out, b"trak", |out| {
            // It is switched on and part of the film.
            full(out, b"tkhd", 0, 3, |out| {
                numbers(out, &[made, made, TRACK, 0, length, 0, 0, 0, 0]);
                numbers(out, &UPRIGHT);
                numbers(out, &[header.width << 16, header.height << 16]);
            });
            boxed(out, b"mdia", |out| {
                full(out, b"mdhd", 0, 0, |out| {
                    // The language is unknown.
                    numbers(out, &[made, made, SCALE, length, 0x55C4_0000]);
                });
                full(out, b"hdlr", 0, 0, |out| {
                    out.extend(b"\0\0\0\0vide");
                    out.extend([0; 12]);
                    out.extend(b"Roomwright\0");
                });
                boxed(out, b"minf", |out| {
                    full(out, b"vmhd", 0, 1, |out| numbers(out, &[0, 0]));
                    boxed(out, b"dinf", |out| {
                        full(out, b"dref", 0, 0, |out| {
                            numbers(out, &[1]);
                            // The pictures are in this very file.
                            full(out, b"url ", 0, 1, |_| {});
                        });
                    });
                    table(out, header, finished);
                });
            });
        });
        if finished.is_none() {
            boxed(out, b"mvex", |out| {
                full(out, b"trex", 0, 0, |out| numbers(out, &[TRACK, 1, 0, 0, 0]));
            });
        }
        title(out, &header.title);
    });
}

/// How the pictures are encoded, and where and when each one is.
fn table(out: &mut Vec<u8>, header: &Header, finished: Option<(&[Picture], u64)>) {
    let (pictures, end) = finished.unwrap_or_default();
    boxed(out, b"stbl", |out| {
        full(out, b"stsd", 0, 0, |out| {
            numbers(out, &[1]);
            boxed(out, b"avc1", |out| {
                out.extend([0, 0, 0, 0, 0, 0, 0, 1]);
                out.extend([0; 16]);
                out.extend((header.width as u16).to_be_bytes());
                out.extend((header.height as u16).to_be_bytes());
                // 72 dots per inch, and one picture at a time.
                numbers(out, &[0x48_0000, 0x48_0000, 0]);
                out.extend(1u16.to_be_bytes());
                out.extend([0; 32]);
                out.extend([0, 24, 0xFF, 0xFF]);
                boxed(out, b"avcC", |out| out.extend(header.parameters.to_file()));
                // Colours as in HD television, whatever the size.
                boxed(out, b"colr", |out| out.extend(b"nclx\0\x01\0\x01\0\x01\0"));
            });
        });
        full(out, b"stts", 0, 0, |out| {
            let next = pictures.iter().skip(1).map(|picture| picture.time).chain([end]);
            let mut lengths: Vec<(u32, u32)> = Vec::new();
            for (picture, next) in pictures.iter().zip(next) {
                let lasts = u32::try_from(next.saturating_sub(picture.time)).unwrap_or(u32::MAX);
                match lengths.last_mut() {
                    Some((count, same)) if *same == lasts => *count += 1,
                    _ => lengths.push((1, lasts)),
                }
            }
            out.extend(number(lengths.len()));
            lengths.into_iter().for_each(|(count, lasts)| numbers(out, &[count, lasts]));
        });
        full(out, b"stss", 0, 0, |out| {
            let keys = (1..).zip(pictures).filter(|(_, it)| it.is_key).map(|(number, _)| number);
            let keys: Vec<u32> = keys.collect();
            out.extend(number(keys.len()));
            numbers(out, &keys);
        });
        full(out, b"stsc", 0, 0, |out| {
            // Every picture lies by itself.
            let runs: &[u32] = if pictures.is_empty() { &[0] } else { &[1, 1, 1, 1] };
            numbers(out, runs);
        });
        full(out, b"stsz", 0, 0, |out| {
            numbers(out, &[0]);
            out.extend(number(pictures.len()));
            pictures.iter().for_each(|picture| numbers(out, &[picture.size]));
        });
        let is_small = pictures.last().is_none_or(|last| last.at <= u64::from(u32::MAX));
        if is_small {
            full(out, b"stco", 0, 0, |out| {
                out.extend(number(pictures.len()));
                pictures.iter().for_each(|picture| numbers(out, &[picture.at as u32]));
            });
        } else {
            full(out, b"co64", 0, 0, |out| {
                out.extend(number(pictures.len()));
                pictures.iter().for_each(|picture| out.extend(picture.at.to_be_bytes()));
            });
        }
    });
}

/// The title, where Windows and most players look for it.
fn title(out: &mut Vec<u8>, title: &str) {
    boxed(out, b"udta", |out| {
        full(out, b"meta", 0, 0, |out| {
            full(out, b"hdlr", 0, 0, |out| {
                out.extend(b"\0\0\0\0mdirappl");
                out.extend([0; 9]);
            });
            boxed(out, b"ilst", |out| {
                boxed(out, b"\xA9nam", |out| {
                    boxed(out, b"data", |out| {
                        numbers(out, &[1, 0]);
                        out.extend(title.as_bytes());
                    });
                });
            });
        });
    });
}

/// One box of a file.
struct Found {
    kind: [u8; 4],
    /// Where its contents begin.
    start: u64,
    end: u64,
}

/// `None` at the end, or where the file was cut off.
fn next_box<R: Read + Seek>(source: &mut R, at: u64, limit: u64) -> io::Result<Option<Found>> {
    let Some(head) = read_at(source, at, limit.saturating_sub(at).min(16))? else {
        return Ok(None);
    };
    let mut head = Reader(&head);
    let (Some(small), Some(kind)) = (head.u32(), head.array::<4>()) else { return Ok(None) };
    let (size, used) = match small {
        1 => (head.u64().unwrap_or(0), 16),
        0 => (limit - at, 8),
        small => (u64::from(small), 8),
    };
    let end = at.checked_add(size).filter(|end| size >= used && *end <= limit);
    Ok(end.map(|end| Found { kind, start: at + used, end }))
}

/// Reads what a film consists of, whether it was finished or not.
pub(crate) fn read<R: Read + Seek>(source: &mut R) -> Result<Contents, FilmError> {
    let length = source.seek(SeekFrom::End(0))?;
    let mut contents: Option<Contents> = None;
    let mut room = None;
    let mut at = 0;
    let mut used = 0;
    let mut fragment: Option<Picture> = None;
    while let Some(found) = next_box(source, at, length)? {
        match &found.kind {
            b"free" if room.is_none() => room = Some(at),
            b"moov" => {
                let size = found.end - found.start;
                if size > MOST_DESCRIPTION {
                    return Err(FilmError::Damaged);
                }
                let body = read_at(source, found.start, size)?.ok_or(FilmError::Damaged)?;
                let read = read_movie(&body, length)?;
                // The table at the end counts, even if the fragments are still in sight.
                if read.is_finished || contents.is_none() {
                    contents = Some(read);
                }
            }
            b"moof" => {
                let size = found.end - found.start;
                let body = read_at(source, found.start, size.min(4096))?;
                fragment = body.and_then(|body| read_fragment(&body, at));
            }
            b"mdat" => {
                if let (Some(contents), Some(picture)) = (&mut contents, fragment.take())
                    && !contents.is_finished
                    && picture.at >= found.start
                    && picture.at + u64::from(picture.size) <= found.end
                    && contents.pictures.last().is_none_or(|last| last.time < picture.time)
                {
                    contents.pictures.push(picture);
                }
            }
            _ => {}
        }
        at = found.end;
        if fragment.is_none() {
            used = at;
        }
    }
    let mut contents = contents.ok_or(FilmError::Damaged)?;
    if !contents.is_finished {
        contents.room = room.ok_or(FilmError::Damaged)?;
        contents.used = used;
        contents.end = contents.pictures.last().map_or(0, |last| last.time);
    }
    Ok(contents)
}

/// The contents of the first box of this kind.
fn find<'a>(mut body: Reader<'a>, wanted: &[u8; 4]) -> Option<Reader<'a>> {
    while let (Some(size), Some(kind)) = (body.u32(), body.array::<4>()) {
        let inside = body.take((size as usize).checked_sub(8)?)?;
        if kind == *wanted {
            return Some(Reader(inside));
        }
    }
    None
}

fn read_fragment(body: &[u8], at: u64) -> Option<Picture> {
    let track = find(Reader(body), b"traf")?;
    let mut due = find(track, b"tfdt")?;
    let version = due.u32()? >> 24;
    let time = if version == 1 { due.u64()? } else { u64::from(due.u32()?) };
    let mut run = find(track, b"trun")?;
    let (0x701, 1) = (run.u32()?, run.u32()?) else { return None };
    let (place, _, size, flags) = (run.u32()?, run.u32()?, run.u32()?, run.u32()?);
    Some(Picture { time, is_key: flags == KEY, at: at + u64::from(place), size })
}

/// A list of numbers behind a version and their count.
fn list(body: Option<Reader<'_>>) -> Option<Vec<u32>> {
    let mut body = body?;
    let (_, count) = (body.u32()?, body.u32()? as usize);
    let bytes = body.take(count.checked_mul(4)?)?;
    Some(bytes.chunks_exact(4).filter_map(|bytes| Reader(bytes).u32()).collect())
}

fn read_movie(body: &[u8], length: u64) -> Result<Contents, FilmError> {
    let (header, tables) = read_header(body).ok_or(FilmError::Damaged)?;
    let is_finished = find(Reader(body), b"mvex").is_none();
    let mut contents =
        Contents { header, pictures: Vec::new(), end: 0, is_finished, used: length, room: 0 };
    if is_finished {
        (contents.pictures, contents.end) = read_table(tables, length).ok_or(FilmError::Damaged)?;
    }
    Ok(contents)
}

fn read_header(body: &[u8]) -> Option<(Header, Reader<'_>)> {
    let mut film = find(Reader(body), b"mvhd")?;
    let made = (film.u32()? >> 24 == 0).then(|| film.u32())??;
    let media = find(find(Reader(body), b"trak")?, b"mdia")?;
    let tables = find(find(media, b"minf")?, b"stbl")?;
    let mut kinds = find(tables, b"stsd")?;
    kinds.take(8)?;
    let mut video = find(kinds, b"avc1")?;
    video.take(24)?;
    let (width, height) = (u32::from(video.u16()?), u32::from(video.u16()?));
    video.take(50)?;
    let parameters = Parameters::from_file(find(video, b"avcC")?.0)?;
    let title = || {
        let mut meta = find(find(Reader(body), b"udta")?, b"meta")?;
        meta.u32()?;
        let mut data = find(find(find(meta, b"ilst")?, b"\xA9nam")?, b"data")?;
        data.take(8)?;
        Some(String::from_utf8_lossy(data.0).into_owned())
    };
    let began = (i64::from(made) - EPOCH) * 1000;
    let title = title().unwrap_or_default();
    Some((Header { width, height, parameters, began, title }, tables))
}

/// Reads the tables this program writes, in which every picture lies by itself.
fn read_table(tables: Reader<'_>, length: u64) -> Option<(Vec<Picture>, u64)> {
    let mut sizes = find(tables, b"stsz")?;
    let (_, 0, count) = (sizes.u32()?, sizes.u32()?, sizes.u32()? as usize) else {
        return None;
    };
    let sizes = sizes.take(count.checked_mul(4)?)?;
    let places: Vec<u64> = match list(find(tables, b"stco")) {
        Some(places) => places.into_iter().map(u64::from).collect(),
        None => {
            let mut places = find(tables, b"co64")?;
            let (_, count) = (places.u32()?, places.u32()? as usize);
            let bytes = places.take(count.checked_mul(8)?)?;
            bytes.chunks_exact(8).filter_map(|bytes| Reader(bytes).u64()).collect()
        }
    };
    let keys = list(find(tables, b"stss"))?;
    if places.len() != count {
        return None;
    }
    let mut lengths = find(tables, b"stts")?;
    let (_, runs) = (lengths.u32()?, lengths.u32()?);
    let mut run = (0u32, 0u32);
    let mut left = runs;
    let mut time = 0u64;
    let mut pictures = Vec::with_capacity(count);
    let mut keys = keys.into_iter().peekable();
    for (index, (size, at)) in sizes.chunks_exact(4).zip(places).enumerate() {
        while run.0 == 0 {
            left = left.checked_sub(1)?;
            run = (lengths.u32()?, lengths.u32()?);
        }
        run.0 -= 1;
        let size = Reader(size).u32()?;
        if at.checked_add(u64::from(size))? > length {
            return None;
        }
        let is_key = keys.next_if_eq(&(u32::try_from(index).ok()? + 1)).is_some();
        pictures.push(Picture { time, is_key, at, size });
        time += u64::from(run.1);
    }
    Some((pictures, time))
}
