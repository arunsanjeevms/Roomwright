//! Matroska files. Every picture is in a cluster of its own, so what is there can be
//! played at any time. What makes jumping fast is added at the end.

use std::io::{self, Read, Seek, SeekFrom, Write};

use crate::{
    Contents, FilmError, Header, Picture,
    avc::Parameters,
    bytes::{Reader, read_at},
};

const EBML: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114D_9B74;
const SEEK: u32 = 0x4DBB;
const SEEK_ID: u32 = 0x53AB;
const SEEK_POSITION: u32 = 0x53AC;
const VOID: u32 = 0xEC;
const INFO: u32 = 0x1549_A966;
const TIME_SCALE: u32 = 0x2A_D7B1;
const DURATION: u32 = 0x4489;
const DATE: u32 = 0x4461;
const TITLE: u32 = 0x7BA9;
const MADE_WITH: u32 = 0x4D80;
const WRITTEN_BY: u32 = 0x5741;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK: u32 = 0xAE;
const CODEC_PRIVATE: u32 = 0x63A2;
const VIDEO: u32 = 0xE0;
const WIDTH: u32 = 0xB0;
const HEIGHT: u32 = 0xBA;
const CLUSTER: u32 = 0x1F43_B675;
const TIME: u32 = 0xE7;
const BLOCK: u32 = 0xA3;
const CUES: u32 = 0x1C53_BB6B;
const CUE: u32 = 0xBB;

/// The size of something that hasn't ended yet, in as many bytes as its final size.
const OPEN: [u8; 8] = [0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
/// Kept free at the start, for a list of where to find what.
const SEEK_ROOM: usize = 96;
/// A length is an element of this many bytes.
const DURATION_ROOM: usize = 11;
/// Seconds from 1970 to 2001, where Matroska starts to count.
const EPOCH: i64 = 978_307_200;
/// Everything but the pictures is small. Whatever is larger is damaged.
const MOST_DESCRIPTION: u64 = 256 * 1024 * 1024;

pub(crate) struct MkvWriter<W> {
    out: W,
    /// Where the next byte goes.
    at: u64,
    places: Places,
    pictures: Vec<Picture>,
}

/// What is filled in at the end, and where it goes. Matroska counts places from the
/// start of the segment.
#[derive(Clone, Copy, Default)]
struct Places {
    segment: u64,
    info: u64,
    duration: u64,
    tracks: u64,
}

impl<W: Write + Seek> MkvWriter<W> {
    pub fn new(mut out: W, header: &Header) -> io::Result<Self> {
        let (bytes, places) = opening(header);
        out.write_all(&bytes)?;
        Ok(Self { out, at: bytes.len() as u64, places, pictures: Vec::new() })
    }

    /// Goes on with a file that wasn't finished, right after its last picture.
    pub fn resume(mut out: W, contents: Contents) -> io::Result<Self> {
        out.seek(SeekFrom::Start(contents.used))?;
        let Contents { header, pictures, used: at, .. } = contents;
        // The start always looks the same for the same film.
        let places = opening(&header).1;
        Ok(Self { out, at, places, pictures })
    }

    pub fn add(&mut self, time: u64, is_key: bool, data: &[u8]) -> io::Result<()> {
        let size = u32::try_from(data.len()).map_err(|_| io::ErrorKind::FileTooLarge)?;
        let mut bytes = Vec::with_capacity(32 + data.len());
        element(&mut bytes, CLUSTER, |out| {
            number(out, TIME, time);
            element(out, BLOCK, |out| {
                // The first track, no time beyond that of the cluster.
                out.extend([0x81, 0, 0, if is_key { 0x80 } else { 0 }]);
                out.extend(data);
            });
        });
        self.out.write_all(&bytes)?;
        self.at += bytes.len() as u64;
        self.pictures.push(Picture { time, is_key, at: self.at - u64::from(size), size });
        Ok(())
    }

    /// `end` is when the last picture was over.
    pub fn finish(mut self, end: u64) -> io::Result<W> {
        let Places { segment, info, duration, tracks } = self.places;
        let mut bytes = Vec::new();
        let keys: Vec<&Picture> = self.pictures.iter().filter(|it| it.is_key).collect();
        if !keys.is_empty() {
            element(&mut bytes, CUES, |out| {
                for key in keys {
                    element(out, CUE, |out| {
                        number(out, 0xB3, key.time);
                        element(out, 0xB7, |out| {
                            number(out, 0xF7, 1);
                            number(out, 0xF1, key.at - before(key) - segment);
                        });
                    });
                }
            });
        }
        self.out.write_all(&bytes)?;
        self.out.flush()?;

        let mut list = Vec::new();
        element(&mut list, SEEK_HEAD, |out| {
            for (id, place) in [(INFO, info), (TRACKS, tracks), (CUES, self.at)] {
                element(out, SEEK, |out| {
                    element(out, SEEK_ID, |out| out.extend(id.to_be_bytes()));
                    number(out, SEEK_POSITION, place - segment);
                });
            }
        });
        let left = SEEK_ROOM - list.len();
        nothing(&mut list, left);
        let mut lasts = Vec::new();
        element(&mut lasts, DURATION, |out| out.extend((end as f64).to_be_bytes()));
        let size = self.at + bytes.len() as u64 - segment;
        for (at, bytes) in [
            (segment, &list),
            (duration, &lasts),
            // Only now that all is there, the segment gets its end.
            (segment - 8, &(size | 1 << 56).to_be_bytes().to_vec()),
        ] {
            self.out.seek(SeekFrom::Start(at))?;
            self.out.write_all(bytes)?;
        }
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

/// How many bytes of a picture's cluster come before the picture itself.
fn before(picture: &Picture) -> u64 {
    let mut bytes = Vec::new();
    number(&mut bytes, TIME, picture.time);
    // Two elements with sizes of four bytes, and what a block begins with.
    (4 + 4 + bytes.len() + 1 + 4 + 4) as u64
}

/// Everything up to the first picture.
fn opening(header: &Header) -> (Vec<u8>, Places) {
    let mut out = Vec::new();
    element(&mut out, EBML, |out| {
        for (id, value) in [(0x4286, 1), (0x42F7, 1), (0x42F2, 4), (0x42F3, 8)] {
            number(out, id, value);
        }
        element(out, 0x4282, |out| out.extend(b"matroska"));
        number(out, 0x4287, 4);
        number(out, 0x4285, 2);
    });
    identifier(&mut out, SEGMENT);
    out.extend(OPEN);
    let mut places = Places { segment: out.len() as u64, ..Places::default() };
    nothing(&mut out, SEEK_ROOM);
    places.info = out.len() as u64;
    let mut duration = 0;
    element(&mut out, INFO, |out| {
        number(out, TIME_SCALE, 1_000_000);
        duration = out.len() as u64;
        nothing(out, DURATION_ROOM);
        let made = (header.began - EPOCH * 1000).saturating_mul(1_000_000);
        element(out, DATE, |out| out.extend(made.to_be_bytes()));
        element(out, TITLE, |out| out.extend(header.title.as_bytes()));
        for id in [MADE_WITH, WRITTEN_BY] {
            element(out, id, |out| out.extend(b"Roomwright"));
        }
    });
    places.duration = duration;
    places.tracks = out.len() as u64;
    element(&mut out, TRACKS, |out| {
        element(out, TRACK, |out| {
            // Track 1, a video, in which no block holds several pictures.
            for (id, value) in [(0xD7, 1), (0x73C5, 1), (0x83, 1), (0x9C, 0)] {
                number(out, id, value);
            }
            element(out, 0x86, |out| out.extend(b"V_MPEG4/ISO/AVC"));
            element(out, CODEC_PRIVATE, |out| out.extend(header.parameters.to_file()));
            element(out, VIDEO, |out| {
                number(out, WIDTH, u64::from(header.width));
                number(out, HEIGHT, u64::from(header.height));
                // Colours as in HD television, whatever the size.
                element(out, 0x55B0, |out| {
                    for id in [0x55B1, 0x55B9, 0x55BA, 0x55BB] {
                        number(out, id, 1);
                    }
                });
            });
        });
    });
    (out, places)
}

/// Identifiers carry their own length.
fn identifier(out: &mut Vec<u8>, id: u32) {
    let bytes = id.to_be_bytes();
    let used = bytes.iter().position(|byte| *byte != 0).unwrap_or(3);
    out.extend(&bytes[used..]);
}

/// Appends an element: its identifier, its size and what `fill` puts into it. The size
/// always takes four bytes, so that it is known beforehand where things go.
fn element(out: &mut Vec<u8>, id: u32, fill: impl FnOnce(&mut Vec<u8>)) {
    let is_double = id == DURATION;
    identifier(out, id);
    let start = out.len();
    let room = if is_double { 1 } else { 4 };
    out.extend(std::iter::repeat_n(0, room));
    fill(out);
    let size = (out.len() - start - room) as u32;
    if is_double {
        out[start] = 0x80 | size as u8;
    } else {
        out[start..start + 4].copy_from_slice(&(size | 1 << 28).to_be_bytes());
    }
}

fn number(out: &mut Vec<u8>, id: u32, value: u64) {
    let bytes = value.to_be_bytes();
    let used = bytes.iter().position(|byte| *byte != 0).unwrap_or(7);
    identifier(out, id);
    out.push(0x80 | (8 - used) as u8);
    out.extend(&bytes[used..]);
}

/// Fills exactly this many bytes, at least two and at most 128.
fn nothing(out: &mut Vec<u8>, room: usize) {
    out.extend([VOID as u8, 0x80 | (room - 2) as u8]);
    out.extend(std::iter::repeat_n(0, room - 2));
}

/// The head of an element: what it is, where it starts and where it ends. `None` for the
/// end if it is still open.
struct Head {
    id: u32,
    start: u64,
    end: Option<u64>,
}

fn next_head(bytes: &[u8], at: u64) -> Option<Head> {
    let mut reader = Reader(bytes);
    let first = *bytes.first()?;
    let length = first.leading_zeros() as usize + 1;
    if length > 4 {
        return None;
    }
    let id = reader.take(length)?.iter().fold(0u32, |id, byte| id << 8 | u32::from(*byte));
    let first = *reader.0.first()?;
    let width = first.leading_zeros() as usize + 1;
    if width > 8 {
        return None;
    }
    let size = reader.take(width)?.iter().fold(0u64, |size, byte| size << 8 | u64::from(*byte));
    let most = (1u64 << (7 * width)) - 1;
    let size = size & most;
    let start = at + (length + width) as u64;
    let end = if size == most { None } else { Some(start.checked_add(size)?) };
    Some(Head { id, start, end })
}

/// The next element of a file, unless it ends too early.
fn next_element<R: Read + Seek>(source: &mut R, at: u64, limit: u64) -> io::Result<Option<Head>> {
    let head = read_at(source, at, limit.saturating_sub(at).min(12))?;
    let found = head.and_then(|head| next_head(&head, at));
    Ok(found.filter(|found| found.end.is_none_or(|end| end <= limit)))
}

/// The contents of the first element of this kind.
fn find(mut body: Reader<'_>, wanted: u32) -> Option<Reader<'_>> {
    loop {
        let head = next_head(body.0, 0)?;
        body.take(head.start as usize)?;
        let inside = body.take(usize::try_from(head.end? - head.start).ok()?)?;
        if head.id == wanted {
            return Some(Reader(inside));
        }
    }
}

fn unsigned(body: Option<Reader<'_>>) -> Option<u64> {
    let bytes = body?.0;
    (bytes.len() <= 8).then(|| bytes.iter().fold(0, |number, byte| number << 8 | u64::from(*byte)))
}

/// Reads what a film consists of, whether it was finished or not.
pub(crate) fn read<R: Read + Seek>(source: &mut R) -> Result<Contents, FilmError> {
    let length = source.seek(SeekFrom::End(0))?;
    let opening = next_element(source, 0, length)?.filter(|it| it.id == EBML);
    let at = opening.and_then(|it| it.end).ok_or(FilmError::Damaged)?;
    let segment = next_element(source, at, length)?.filter(|it| it.id == SEGMENT);
    let segment = segment.ok_or(FilmError::Damaged)?;
    let is_finished = segment.end.is_some();
    let limit = segment.end.unwrap_or(length);

    let (mut info, mut track) = (None, None);
    let mut pictures: Vec<Picture> = Vec::new();
    let mut at = segment.start;
    let mut used = at;
    while let Some(found) = next_element(source, at, limit)? {
        let Some(end) = found.end else { break };
        match found.id {
            CLUSTER => {
                let head = read_at(source, found.start, (end - found.start).min(32))?;
                let Some(picture) = head.and_then(|head| read_cluster(&head, &found)) else {
                    return Err(FilmError::Damaged);
                };
                if pictures.last().is_none_or(|last| last.time < picture.time) {
                    pictures.push(picture);
                }
            }
            INFO | TRACKS if end - found.start <= MOST_DESCRIPTION => {
                let body = read_at(source, found.start, end - found.start)?;
                *(if found.id == INFO { &mut info } else { &mut track }) = body;
            }
            _ => {}
        }
        at = end;
        used = end;
    }
    let (info, track) = info.zip(track).ok_or(FilmError::Damaged)?;
    let header = read_header(Reader(&info), Reader(&track)).ok_or(FilmError::Damaged)?;
    let last = pictures.last().map_or(0, |last| last.time);
    let duration = find(Reader(&info), DURATION).and_then(|mut body| body.u64());
    let end = duration.map(f64::from_bits).filter(|end| end.is_finite() && *end >= 0.0);
    let end = end.map_or(last, |end| (end as u64).max(last));
    Ok(Contents { header, pictures, end, is_finished, used, room: 0 })
}

fn read_header(info: Reader<'_>, tracks: Reader<'_>) -> Option<Header> {
    let track = find(tracks, TRACK)?;
    let video = find(track, VIDEO)?;
    let size = |id| u32::try_from(unsigned(find(video, id))?).ok();
    let (width, height) = (size(WIDTH)?, size(HEIGHT)?);
    let parameters = Parameters::from_file(find(track, CODEC_PRIVATE)?.0)?;
    let made = find(info, DATE)?.u64()? as i64;
    let title = find(info, TITLE)
        .map_or_else(String::new, |title| String::from_utf8_lossy(title.0).into_owned());
    Some(Header { width, height, parameters, began: made / 1_000_000 + EPOCH * 1000, title })
}

/// `head` is what the cluster begins with.
fn read_cluster(head: &[u8], cluster: &Head) -> Option<Picture> {
    let time = unsigned(find(Reader(head), TIME))?;
    let mut at = 0;
    loop {
        let found = next_head(head.get(at..)?, cluster.start + at as u64)?;
        let end = found.end.filter(|end| Some(*end) <= cluster.end)?;
        if found.id != BLOCK {
            at = usize::try_from(end - cluster.start).ok()?;
            continue;
        }
        let start = usize::try_from(found.start - cluster.start).ok()?;
        let [0x81, 0, 0, flags] = *head.get(start..start + 4)? else { return None };
        let size = u32::try_from((end - found.start).checked_sub(4)?).ok()?;
        return Some(Picture { time, is_key: flags & 0x80 != 0, at: found.start + 4, size });
    }
}
