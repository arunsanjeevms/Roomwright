//! Films from the encoder through a file and back: once with the decoder of this
//! project, and once with Windows' own player, which knows nothing about how they
//! were made.

use std::{fs::File, path::Path};

use rw_media::{Frame, H264Decoder, H264Encoder, TestPattern, compare::difference, h264::probe};
use rw_proto::MediaPayload;
use rw_record::{Film, FilmFile, FilmWriter, Header, Kind, Parameters, RecordingKey};
use windows::{
    Win32::{
        Media::MediaFoundation::{
            IMFMediaBuffer, IMFSample, IMFSourceReader, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE,
            MF_MT_SUBTYPE, MF_PD_DURATION, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
            MF_SOURCE_READER_MEDIASOURCE, MF_SOURCE_READERF_ENDOFSTREAM, MF_VERSION,
            MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Video, MFSTARTUP_LITE,
            MFStartup, MFVideoFormat_NV12,
        },
        System::Com::StructuredStorage::{PROPVARIANT, PropVariantToInt64},
    },
    core::{HSTRING, init_mta},
};

const SIZE: (u32, u32) = (640, 360);
const COUNT: u64 = 14;
const KINDS: [(Kind, &str); 2] = [(Kind::Mp4, "mp4"), (Kind::Mkv, "mkv")];
const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

/// Pictures don't come at a steady pace: nothing is recorded while nothing changes.
fn time(step: u64) -> u64 {
    step * 400 + if step > 6 { 45_000 } else { 0 }
}

fn frame(step: u64) -> Frame {
    TestPattern::new(5, SIZE.0, SIZE.1).frame_at(step)
}

fn record(path: &Path, kind: Kind, key: Option<&RecordingKey>, finish: bool) {
    let file = File::options().read(true).write(true).create_new(true).open(path).unwrap();
    let mut file = Some(FilmFile::create(file, key).unwrap());
    let mut encoder = H264Encoder::for_recording(70);
    let mut writer = None;
    for step in 0..COUNT {
        let Some(MediaPayload::H264 { key, data }) =
            encoder.encode(&frame(step), step == 10).unwrap()
        else {
            panic!("every picture gives a packet");
        };
        assert_eq!(key, step == 0 || step == 10);
        let writer = writer.get_or_insert_with(|| {
            let parameters = Parameters::find(&data).unwrap();
            let (width, height) = SIZE;
            let title = "Amira Khan".into();
            let header = Header { width, height, parameters, began: 1_767_000_000_000, title };
            FilmWriter::new(kind, file.take().unwrap(), header).unwrap()
        });
        writer.add(time(step), key, &data).unwrap();
    }
    let mut writer = writer.unwrap();
    if finish {
        writer.finish(time(COUNT)).unwrap();
    } else {
        writer.flush().unwrap();
    }
}

struct Seen {
    /// In milliseconds.
    times: Vec<u64>,
    frames: Vec<Frame>,
    /// Only a finished file says it.
    length: Option<u64>,
}

/// Plays a file with what Windows brings along.
fn play(path: &Path) -> windows::core::Result<Seen> {
    // SAFETY: every pointer lives longer than the call it is for, and buffers are only
    // read while they are locked.
    unsafe {
        let reader: IMFSourceReader =
            MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), None)?;
        let native = reader.GetNativeMediaType(VIDEO, 0)?;
        let size = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
        assert_eq!(((size >> 32) as u32, size as u32), SIZE);
        let format = MFCreateMediaType()?;
        format.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        format.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        reader.SetCurrentMediaType(VIDEO, None, &format)?;
        let length: Option<PROPVARIANT> = reader
            .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
            .ok();
        let length = length.map(|length| PropVariantToInt64(&length)).transpose()?;
        let length = length.map(|length| length as u64 / 10_000);
        let mut seen = Seen { times: Vec::new(), frames: Vec::new(), length };
        loop {
            let (mut flags, mut due, mut sample) = (0, 0, None::<IMFSample>);
            reader.ReadSample(
                VIDEO,
                0,
                None,
                Some(&mut flags),
                Some(&mut due),
                Some(&mut sample),
            )?;
            if let Some(sample) = sample {
                seen.times.push(due as u64 / 10_000);
                seen.frames.push(to_frame(&sample.ConvertToContiguousBuffer()?)?);
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(seen);
            }
        }
    }
}

/// Good enough to tell pictures apart: only how bright they are.
fn to_frame(buffer: &IMFMediaBuffer) -> windows::core::Result<Frame> {
    let mut memory = std::ptr::null_mut();
    let mut length = 0;
    // SAFETY: the memory is only used until it is unlocked.
    let bright = unsafe {
        buffer.Lock(&mut memory, None, Some(&mut length))?;
        let bytes = std::slice::from_raw_parts(memory, length as usize).to_vec();
        buffer.Unlock()?;
        bytes
    };
    let pixels = bright[..(SIZE.0 * SIZE.1) as usize]
        .iter()
        .flat_map(|light| {
            let light = ((f32::from(*light) - 16.0) * 255.0 / 219.0).clamp(0.0, 255.0) as u8;
            [light, light, light, 255]
        })
        .collect();
    Ok(Frame::new(SIZE.0, SIZE.1, pixels).unwrap())
}

fn without_colour(mut frame: Frame) -> Frame {
    for pixel in frame.pixels.chunks_exact_mut(4) {
        let [blue, green, red] = [pixel[0], pixel[1], pixel[2]].map(f32::from);
        // As in HD television.
        pixel[..3].fill((0.0722 * blue + 0.7152 * green + 0.2126 * red) as u8);
    }
    frame
}

fn is_supported() -> bool {
    probe().encode && probe().decode
}

#[test]
fn windows_plays_what_was_recorded() {
    if !is_supported() {
        return;
    }
    init_mta().unwrap();
    // SAFETY: it stays started until the program ends.
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE).unwrap() };
    let folder = tempfile::tempdir().unwrap();
    for (kind, ending) in KINDS {
        for finish in [true, false] {
            let path = folder.path().join(format!("{finish}.{ending}"));
            record(&path, kind, None, finish);
            let seen = play(&path).unwrap_or_else(|error| panic!("{path:?}: {error}"));
            let times: Vec<u64> = (0..COUNT).map(time).collect();
            assert_eq!(seen.times, times, "{path:?}");
            for (step, frame_seen) in (0..COUNT).zip(&seen.frames) {
                let found = difference(&without_colour(frame(step)), frame_seen).unwrap();
                assert!(found.mean < 3.0, "{path:?}, step {step}: {found:?}");
            }
            if finish {
                assert_eq!(seen.length, Some(time(COUNT)), "{path:?}");
            }
        }
    }
}

#[test]
fn any_place_can_be_shown_from_the_key_frame_before_it() {
    if !is_supported() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let key = RecordingKey::new("blue whale 7").unwrap();
    for (kind, ending) in KINDS {
        for key in [None, Some(&key)] {
            let path = folder.path().join(format!("{}.{ending}", key.is_some()));
            record(&path, kind, key, true);
            let keys: Vec<RecordingKey> = key.into_iter().cloned().collect();
            let mut film = Film::open_path(&path, &keys).unwrap();
            let mut decoder = H264Decoder::new(SIZE.0, SIZE.1).unwrap();
            for step in 10..COUNT {
                let packet = film.read(step as usize).unwrap();
                let shown = decoder.decode(&packet).unwrap().expect("a picture");
                assert!(difference(&frame(step), &shown).unwrap().mean < 3.0);
            }
        }
    }
}

/// A page full of text, with a few letters more in every picture.
fn page(step: u32) -> Frame {
    let (width, height) = (1280, 720);
    let mut page = Frame::filled(width, height, [255, 255, 255, 255]).unwrap();
    let written = 4_000 + step * 6;
    for (index, pixel) in page.pixels.chunks_exact_mut(4).enumerate() {
        let (x, y) = (index as u32 % width, index as u32 / width);
        let letter = y / 18 * (width / 9) + x / 9;
        // Every letter is made of a few strokes, and there are gaps between them.
        let stroke = (letter * 7 + x % 9 / 2 * 5 + y % 18 / 3 * 3) % 11 < 4;
        if letter < written && stroke && x % 9 < 7 && y % 18 < 13 {
            pixel[..3].fill(30);
        }
    }
    page
}

/// What a lesson takes. A still screen adds nothing, and typing hardly anything.
#[test]
fn a_calm_screen_makes_a_small_film() {
    if !is_supported() {
        return;
    }
    let mut sizes = Vec::new();
    for quality in [40, 60, 80] {
        let mut encoder = H264Encoder::for_recording(quality);
        let mut decoder = H264Decoder::new(1280, 720).unwrap();
        let mut packets = Vec::new();
        let mut worst = 0.0f64;
        for step in 0..20 {
            let payload = encoder.encode(&page(step), false).unwrap();
            let Some(MediaPayload::H264 { data, .. }) = payload else { panic!("a packet") };
            packets.push(data.len());
            let shown = decoder.decode(&data).unwrap().expect("a picture");
            worst = worst.max(difference(&page(step), &shown).unwrap().mean);
        }
        let later: usize = packets[1..].iter().sum::<usize>() / 19;
        println!("quality {quality}: {} bytes, then {later}, off by {worst:.1}", packets[0]);
        assert!(later * 20 < packets[0], "{packets:?}");
        assert!(worst < 6.0, "{worst}");
        sizes.push(packets.iter().sum::<usize>());
    }
    assert!(sizes.is_sorted(), "{sizes:?}");
}
