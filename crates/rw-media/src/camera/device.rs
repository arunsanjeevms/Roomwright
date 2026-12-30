//! The camera of this PC, through Media Foundation.

use std::{ffi::c_void, sync::OnceLock};

use windows::{
    Win32::{
        Foundation::{E_ACCESSDENIED, E_NOTIMPL},
        Media::MediaFoundation::{
            IMFActivate, IMFAttributes, IMFMediaBuffer, IMFMediaSource, IMFMediaType, IMFSample,
            IMFSourceReader, IMFSourceReaderEx, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
            MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            MF_E_HW_MFT_FAILED_START_STREAMING, MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED,
            MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE,
            MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
            MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
            MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM,
            MFMediaType_Video, MFVideoFormat_RGB32,
        },
        System::Com::CoTaskMemFree,
    },
    core::{Error, HRESULT, Interface, PWSTR, Result as WindowsResult, init_mta, s, w},
};

use super::{Camera, CameraError};
use crate::{
    BYTES_PER_PIXEL, Frame,
    foundation::{Function, Runtime, created, find, open},
};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// Nobody sees more of it than this, and larger pictures only cost time.
const WANTED: (u32, u32) = (640, 360);
/// Pictures a second. Slower looks like a series of photographs.
const LEAST_PACE: u32 = 15;
/// Kinds of pictures that a camera is asked about. Some offer hundreds.
const MOST_KINDS: u32 = 400;

type CreateAttributes = unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT;
type ListDevices =
    unsafe extern "system" fn(*mut c_void, *mut *mut *mut c_void, *mut u32) -> HRESULT;
type CreateReader =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT;

/// What is needed for cameras besides the rest of Media Foundation. It is loaded when it
/// is needed, because some editions of Windows come without it.
struct Library {
    runtime: &'static Runtime,
    create_attributes: CreateAttributes,
    list_devices: ListDevices,
    create_reader: CreateReader,
}

impl Library {
    fn get() -> Result<&'static Self, CameraError> {
        static LIBRARY: OnceLock<Option<Library>> = OnceLock::new();
        let load = || {
            let log = |error: &Error| tracing::info!(%error, "cameras aren't available");
            Self::load(Runtime::get().ok()?).inspect_err(log).ok()
        };
        LIBRARY.get_or_init(load).as_ref().ok_or(CameraError::Unavailable)
    }

    fn load(runtime: &'static Runtime) -> WindowsResult<Self> {
        let (platform, media, reading) =
            (open(w!("mfplat.dll"))?, open(w!("mf.dll"))?, open(w!("mfreadwrite.dll"))?);
        // SAFETY: the types are those in Microsoft's documentation.
        unsafe {
            use std::mem::transmute;
            Ok(Self {
                runtime,
                create_attributes: transmute::<Function, CreateAttributes>(find(
                    platform,
                    s!("MFCreateAttributes"),
                )?),
                list_devices: transmute::<Function, ListDevices>(find(
                    media,
                    s!("MFEnumDeviceSources"),
                )?),
                create_reader: transmute::<Function, CreateReader>(find(
                    reading,
                    s!("MFCreateSourceReaderFromMediaSource"),
                )?),
            })
        }
    }

    fn attributes(&self) -> WindowsResult<IMFAttributes> {
        // SAFETY: the function returns an object of this type.
        unsafe { created(|object| (self.create_attributes)(object, 1)) }
    }

    /// The cameras here. None of them is switched on by this.
    fn cameras(&self) -> WindowsResult<Vec<IMFActivate>> {
        let wanted = self.attributes()?;
        let (mut list, mut count) = (std::ptr::null_mut::<*mut c_void>(), 0);
        // SAFETY: Windows returns this many objects, which belong to us from then on, in
        // memory that has to be given back.
        unsafe {
            wanted.SetGUID(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            )?;
            (self.list_devices)(wanted.as_raw(), &mut list, &mut count).ok()?;
            if list.is_null() {
                return Ok(Vec::new());
            }
            let found = std::slice::from_raw_parts(list, count as usize);
            let found = found.iter().filter(|camera| !camera.is_null());
            let cameras = found.map(|camera| IMFActivate::from_raw(*camera)).collect();
            CoTaskMemFree(Some(list.cast()));
            Ok(cameras)
        }
    }

    fn reader(&self, source: &IMFMediaSource) -> WindowsResult<IMFSourceReader> {
        let wishes = self.attributes()?;
        // SAFETY: both objects live until the call returns, and the reader keeps its own
        // references.
        unsafe {
            wishes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            created(|object| (self.create_reader)(source.as_raw(), wishes.as_raw(), object))
        }
    }
}

/// Whether there is a camera at all. It isn't switched on for that.
pub fn has_camera() -> bool {
    let look = || {
        init_mta()?;
        Ok(!Library::get()?.cameras()?.is_empty())
    };
    look().unwrap_or_else(|error: CameraError| {
        tracing::info!(%error, "the cameras could not be listed");
        false
    })
}

fn name(camera: &IMFActivate) -> String {
    let (mut text, mut length) = (PWSTR::null(), 0);
    // SAFETY: Windows returns a text that ends with a zero, in memory that has to be
    // given back.
    unsafe {
        if camera
            .GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut text, &mut length)
            .is_err()
            || text.is_null()
        {
            return String::new();
        }
        let name = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0.cast()));
        name
    }
}

/// Which camera to take: tablets also have one at the back, and some laptops one that
/// only sees heat. The lowest number comes first.
fn rank(name: &str) -> usize {
    let name = name.to_lowercase();
    let mut words = name.split(|letter: char| !letter.is_alphanumeric());
    let is_other = words.any(|word| matches!(word, "rear" | "back" | "ir" | "infrared"));
    usize::from(is_other)
}

/// A kind of picture that a camera can take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Offer {
    size: (u32, u32),
    /// Pictures a second.
    pace: u32,
}

/// The smallest that is large and fast enough, or whatever comes closest.
fn choose(offers: &[Offer]) -> Option<usize> {
    let rating = |offer: &Offer| {
        let (width, height) = offer.size;
        let is_large = width >= WANTED.0 && height >= WANTED.1;
        let is_fast = offer.pace >= LEAST_PACE;
        let area = u64::from(width) * u64::from(height);
        // Larger is worse if it is large enough, and better if it isn't.
        let waste = if is_large { area } else { u64::MAX - area };
        (!is_large, !is_fast, waste, offer.pace.abs_diff(LEAST_PACE))
    };
    (0..offers.len()).min_by_key(|at| rating(&offers[*at]))
}

fn halves(both: u64) -> (u32, u32) {
    ((both >> 32) as u32, both as u32)
}

/// Reads pictures from a camera, or from a film during tests.
struct Pictures {
    reader: IMFSourceReader,
    size: (u32, u32),
    /// How far apart two rows are, in bytes. It is negative if the last one comes first.
    stride: i32,
}

impl Pictures {
    fn start(runtime: &Runtime, reader: IMFSourceReader) -> WindowsResult<Self> {
        let format = runtime.media_type()?;
        // SAFETY: every object lives until the call returns.
        unsafe {
            if let Some(best) = Self::best(&reader)? {
                reader.cast::<IMFSourceReaderEx>()?.SetNativeMediaType(VIDEO, &best)?;
            }
            format.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            format.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            reader.SetCurrentMediaType(VIDEO, None, &format)?;
        }
        let mut pictures = Self { reader, size: (0, 0), stride: 0 };
        pictures.look_at_format()?;
        Ok(pictures)
    }

    fn best(reader: &IMFSourceReader) -> WindowsResult<Option<IMFMediaType>> {
        let (mut kinds, mut offers) = (Vec::new(), Vec::new());
        for at in 0..MOST_KINDS {
            // SAFETY: the reader says when there are no more.
            let Ok(kind) = (unsafe { reader.GetNativeMediaType(VIDEO, at) }) else { break };
            // SAFETY: only reads numbers.
            let (size, pace) =
                unsafe { (kind.GetUINT64(&MF_MT_FRAME_SIZE), kind.GetUINT64(&MF_MT_FRAME_RATE)) };
            let Ok(size) = size else { continue };
            let (pictures, seconds) = halves(pace.unwrap_or_default());
            offers.push(Offer { size: halves(size), pace: pictures / seconds.max(1) });
            kinds.push(kind);
        }
        Ok(choose(&offers).map(|at| kinds.swap_remove(at)))
    }

    fn look_at_format(&mut self) -> WindowsResult<()> {
        // SAFETY: only reads numbers.
        unsafe {
            let format = self.reader.GetCurrentMediaType(VIDEO)?;
            self.size = halves(format.GetUINT64(&MF_MT_FRAME_SIZE)?);
            let rows = format.GetUINT32(&MF_MT_DEFAULT_STRIDE);
            // It is a signed number in the place of an unsigned one.
            self.stride = rows.map_or(self.size.0 as i32 * 4, |stride| stride as i32);
        }
        Ok(())
    }

    /// Waits for the next picture. `None` means that there won't be any more.
    fn next(&mut self) -> Result<Option<Frame>, CameraError> {
        loop {
            let (mut flags, mut sample) = (0, None::<IMFSample>);
            // SAFETY: both live until the call returns.
            unsafe {
                self.reader.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&mut flags),
                    None,
                    Some(&mut sample),
                )?;
            }
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                self.look_at_format()?;
            }
            if let Some(sample) = sample {
                // SAFETY: the sample is ours.
                let buffer = unsafe { sample.ConvertToContiguousBuffer()? };
                return self.to_frame(&buffer).map(Some);
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(None);
            }
        }
    }

    fn to_frame(&self, buffer: &IMFMediaBuffer) -> Result<Frame, CameraError> {
        let (mut memory, mut length) = (std::ptr::null_mut(), 0);
        // SAFETY: the memory is only used until it is unlocked, and only as much of it as
        // there is.
        let pixels = unsafe {
            buffer.Lock(&mut memory, None, Some(&mut length))?;
            let bytes = std::slice::from_raw_parts(memory, length as usize);
            let pixels = in_rows(bytes, self.size, self.stride);
            buffer.Unlock()?;
            pixels
        };
        let (width, height) = self.size;
        let pixels = pixels.ok_or(CameraError::BadPicture)?;
        Frame::new(width, height, pixels).map_err(|_| CameraError::BadPicture)
    }
}

/// Puts the rows of a picture in order and without gaps.
fn in_rows(bytes: &[u8], (width, height): (u32, u32), stride: i32) -> Option<Vec<u8>> {
    let (row, apart) = (width as usize * BYTES_PER_PIXEL, stride.unsigned_abs() as usize);
    if row == 0 || apart < row {
        return None;
    }
    let rows: Vec<&[u8]> = bytes.chunks(apart).take(height as usize).collect();
    if rows.len() < height as usize || rows.last()?.len() < row {
        return None;
    }
    let mut pixels = Vec::with_capacity(row * rows.len());
    let mut add = |line: &&[u8]| pixels.extend_from_slice(&line[..row]);
    if stride < 0 {
        rows.iter().rev().for_each(&mut add)
    } else {
        rows.iter().for_each(&mut add)
    }
    // The fourth byte has no meaning here, and may be anything.
    pixels.chunks_exact_mut(BYTES_PER_PIXEL).for_each(|pixel| pixel[3] = 255);
    Some(pixels)
}

/// The camera of this PC, or the most suitable one of several. Its light is on for as
/// long as this lives.
pub struct DefaultCamera {
    source: IMFMediaSource,
    pictures: Pictures,
}

impl DefaultCamera {
    pub fn open() -> Result<Self, CameraError> {
        init_mta()?;
        let library = Library::get()?;
        let mut cameras = library.cameras()?;
        cameras.sort_by_cached_key(|camera| rank(&name(camera)));
        let camera = cameras.first().ok_or(CameraError::NoCamera)?;
        // SAFETY: what is listed as a camera is a source of pictures.
        let source: IMFMediaSource = unsafe { camera.ActivateObject() }.map_err(explain)?;
        let pictures =
            library.reader(&source).and_then(|reader| Pictures::start(library.runtime, reader));
        match pictures {
            Ok(pictures) => Ok(Self { source, pictures }),
            Err(error) => {
                shut(&source);
                Err(explain(error))
            }
        }
    }
}

impl Camera for DefaultCamera {
    fn picture(&mut self) -> Result<Frame, CameraError> {
        match self.pictures.next() {
            Ok(picture) => picture.ok_or(CameraError::Gone),
            Err(CameraError::Windows(error)) => Err(explain(error)),
            Err(error) => Err(error),
        }
    }
}

impl Drop for DefaultCamera {
    fn drop(&mut self) {
        shut(&self.source);
    }
}

fn shut(source: &IMFMediaSource) {
    // SAFETY: nobody uses it after this.
    if let Err(error) = unsafe { source.Shutdown() }
        && error.code() != E_NOTIMPL
    {
        tracing::warn!(%error, "the camera didn't want to go off");
    }
}

fn explain(error: Error) -> CameraError {
    match error.code() {
        code if code == E_ACCESSDENIED => CameraError::NotAllowed,
        code if code == MF_E_HW_MFT_FAILED_START_STREAMING
            || code == MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED =>
        {
            CameraError::InUse
        }
        code if code == MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED => CameraError::Gone,
        _ => CameraError::Windows(error),
    }
}

#[cfg(test)]
mod tests {
    use std::{fs::File, path::Path};

    use rw_proto::MediaPayload;
    use rw_record::{FilmFile, FilmWriter, Header, Kind, Parameters};
    use tempfile::TempDir;
    use windows::{Win32::Media::MediaFoundation::MFCreateSourceReaderFromURL, core::HSTRING};

    use super::*;
    use crate::{H264Encoder, TestPattern, compare::difference};

    const COUNT: u64 = 5;

    fn film(path: &Path, pattern: &TestPattern, (width, height): (u32, u32)) {
        let mut encoder = H264Encoder::for_recording(90);
        let mut writer = None;
        for step in 0..COUNT {
            let packet = encoder.encode(&pattern.frame_at(step), false).unwrap();
            let Some(MediaPayload::H264 { key, data }) = packet else { panic!("no picture") };
            let writer = writer.get_or_insert_with(|| {
                let file = File::create_new(path).unwrap();
                let parameters = Parameters::find(&data).unwrap();
                let title = String::new();
                let header = Header { width, height, parameters, began: 0, title };
                FilmWriter::new(Kind::Mp4, FilmFile::create(file, None).unwrap(), header).unwrap()
            });
            writer.add(step * 100, key, &data).unwrap();
        }
        writer.unwrap().finish(COUNT * 100).unwrap();
    }

    /// No camera is needed to see whether pictures arrive the right way up.
    #[test]
    fn pictures_from_a_film_look_like_the_film() {
        let folder = TempDir::new().unwrap();
        let path = folder.path().join("film.mp4");
        let size = (640, 480);
        let pattern = TestPattern::new(3, size.0, size.1);
        film(&path, &pattern, size);

        let library = Library::get().unwrap();
        let wishes = library.attributes().unwrap();
        // SAFETY: both live until the call returns.
        let reader = unsafe {
            wishes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1).unwrap();
            MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &wishes).unwrap()
        };
        let mut pictures = Pictures::start(library.runtime, reader).unwrap();
        let mut count = 0;
        while let Some(picture) = pictures.next().unwrap() {
            let should = pattern.frame_at(count);
            assert_eq!(picture.size(), size);
            let far = difference(&picture, &should).unwrap().mean;
            let other = TestPattern::new(9, size.0, size.1).frame_at(count);
            let other = difference(&picture, &other).unwrap().mean;
            assert!(far < 4.0 && far * 3.0 < other, "{far} and {other}");
            assert!(picture.pixels.chunks_exact(4).all(|pixel| pixel[3] == 255));
            count += 1;
        }
        assert_eq!(count, COUNT);
    }

    #[test]
    fn the_smallest_picture_that_is_good_enough_is_taken() {
        let offers = |all: &[(u32, u32, u32)]| {
            let offer = |&(width, height, pace)| Offer { size: (width, height), pace };
            all.iter().map(offer).collect::<Vec<_>>()
        };
        let usual =
            [(1920, 1080, 30), (640, 480, 30), (1280, 720, 30), (640, 360, 5), (320, 240, 30)];
        assert_eq!(choose(&offers(&usual)), Some(1));
        assert_eq!(choose(&offers(&[(640, 480, 30), (640, 480, 15), (640, 480, 60)])), Some(1));
        // An old one, and one that is slow at every size.
        assert_eq!(choose(&offers(&[(160, 120, 30), (320, 240, 30)])), Some(1));
        assert_eq!(choose(&offers(&[(1280, 720, 10), (640, 360, 5)])), Some(1));
        assert_eq!(choose(&[]), None);
    }

    #[test]
    fn a_camera_that_looks_at_people_comes_first() {
        assert_eq!(rank("Integrated Camera"), 0);
        assert_eq!(rank("Surface Camera Front"), 0);
        assert_eq!(rank("Blackmagic Studio"), 0);
        for other in ["Surface Camera Rear", "Integrated IR Camera", "Camera (back)"] {
            assert_eq!(rank(other), 1, "{other}");
        }
    }

    #[test]
    fn rows_are_put_in_order() {
        // Two by two pixels, and four bytes that nobody needs at the end of each row.
        let bytes: Vec<u8> = (0..24).collect();
        let first = [0, 1, 2, 255, 4, 5, 6, 255];
        let second = [12, 13, 14, 255, 16, 17, 18, 255];
        assert_eq!(in_rows(&bytes, (2, 2), 12).unwrap(), [first, second].concat());
        assert_eq!(in_rows(&bytes, (2, 2), -12).unwrap(), [second, first].concat());
        assert_eq!(in_rows(&bytes[..19], (2, 2), 12), None);
        assert_eq!(in_rows(&bytes, (2, 3), 12), None);
        assert_eq!(in_rows(&bytes, (4, 2), 12), None);
    }

    /// Only asks for a list. No camera is switched on.
    #[test]
    fn looking_for_a_camera_never_fails() {
        let _ = has_camera();
    }
}
