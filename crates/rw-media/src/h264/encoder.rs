use bytes::Bytes;
use rw_proto::MediaPayload;
use windows::{
    Win32::Media::MediaFoundation::{
        CLSID_MSH264EncoderMFT, CODECAPI_AVEncCommonMeanBitRate, CODECAPI_AVEncCommonQuality,
        CODECAPI_AVEncCommonQualityVsSpeed, CODECAPI_AVEncCommonRateControlMode,
        CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize,
        CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVLowLatencyMode, IMFMediaType,
        MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
        MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_YUV_MATRIX,
        MFNominalRange_16_235, MFVideoFormat_H264, MFVideoFormat_NV12,
        MFVideoInterlace_Progressive, MFVideoTransferMatrix_BT709,
        eAVEncCommonRateControlMode_Quality, eAVEncCommonRateControlMode_UnconstrainedVBR,
        eAVEncH264VProfile_Main,
    },
    core::Result as WindowsResult,
};

use super::{
    coded_size, nv12,
    transform::{Output, Transform},
};
use crate::{Frame, MediaError, error::During};

/// Units of 100 ns, in which Media Foundation counts time.
const SECOND: i64 = 10_000_000;
/// Seconds between key frames nobody asked for. They are large, and a receiver
/// that needs one asks, so this only limits how long an error can last.
const KEY_FRAME_INTERVAL: u32 = 10;
/// The encoder needs some rate. How much time passes between recorded pictures is up
/// to the file.
const RECORDED_RATE: u32 = 5;
/// Whoever jumps to a place waits for all pictures since the last key frame, and each
/// takes a few milliseconds.
const RECORDED_KEYS: u32 = 60;
const RECORDED_BITRATE: u32 = 4_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct H264Settings {
    /// Bits per second to aim for. A 1080p desktop needs about four million.
    pub bitrate: u32,
    /// Pictures per second at most. Sending fewer is fine, and uses less than
    /// `bitrate`.
    pub frame_rate: u32,
}

/// What the encoder keeps to.
#[derive(Clone, Copy, Debug)]
enum Aim {
    /// So many bits per second, however that looks.
    Bitrate(u32),
    /// So good, from 1 to 100, however much that takes.
    Quality(u8),
}

/// Turns frames into an H.264 stream.
///
/// Each stream needs its own encoder. Its payloads must all be sent, in order:
/// after dropping one, ask for a key frame with the next.
pub struct H264Encoder {
    aim: Aim,
    frame_rate: u32,
    /// Pictures between key frames that nobody asked for.
    key_every: u32,
    open: Option<Open>,
}

struct Open {
    transform: Transform,
    /// The size of the frames, not of the pictures the encoder is given.
    size: (u32, u32),
    frames: i64,
}

impl H264Encoder {
    /// Always succeeds. Whether H.264 works shows with the first frame, or with
    /// `probe`.
    pub fn new(settings: H264Settings) -> Self {
        let H264Settings { bitrate, frame_rate } = settings;
        let frame_rate = frame_rate.max(1);
        let key_every = frame_rate.saturating_mul(KEY_FRAME_INTERVAL);
        Self { aim: Aim::Bitrate(bitrate.max(1)), frame_rate, key_every, open: None }
    }

    /// For recordings. Every picture is equally good, from 1 to 100, and one that shows
    /// little that is new takes little room, however much time has passed.
    pub fn for_recording(quality: u8) -> Self {
        Self {
            aim: Aim::Quality(quality.clamp(1, 100)),
            frame_rate: RECORDED_RATE,
            key_every: RECORDED_KEYS,
            open: None,
        }
    }

    /// Changes the bitrate from the next frame on, to follow the network. That
    /// frame is a key frame, so don't do this for small differences.
    ///
    /// Windows' encoder accepts a new bitrate while it runs, but measurements show
    /// that it then keeps to the old one. Starting over is what works.
    pub fn set_bitrate(&mut self, bitrate: u32) {
        let bitrate = bitrate.max(1);
        if !matches!(self.aim, Aim::Bitrate(old) if old == bitrate) {
            self.aim = Aim::Bitrate(bitrate);
            self.open = None;
        }
    }

    /// Starts with a key frame, and sends another on request or when the size
    /// changes. Returns `None` if the encoder needs more before it gives anything.
    /// After an error, the next frame starts a new stream.
    pub fn encode(
        &mut self,
        frame: &Frame,
        force_key: bool,
    ) -> Result<Option<MediaPayload>, MediaError> {
        frame.check()?;
        let mut open = match self.open.take() {
            Some(open) if open.size == frame.size() => open,
            _ => Open::new(frame.size(), self)?,
        };
        let data = open.encode(frame, force_key, self.frame_rate)?;
        self.open = Some(open);
        Ok((!data.is_empty())
            .then(|| MediaPayload::H264 { key: has_key_frame(&data), data: Bytes::from(data) }))
    }
}

impl Open {
    fn new(size: (u32, u32), wanted: &H264Encoder) -> Result<Self, MediaError> {
        let mut transform = Transform::new(&CLSID_MSH264EncoderMFT)?;
        configure(&mut transform, size, wanted).during("setting up the encoder")?;
        Ok(Self { transform, size, frames: 0 })
    }

    fn encode(
        &mut self,
        frame: &Frame,
        force_key: bool,
        frame_rate: u32,
    ) -> Result<Vec<u8>, MediaError> {
        if force_key {
            let request = self.transform.set(&CODECAPI_AVEncVideoForceKeyFrame, 1u32);
            request.during("asking for a key frame")?;
        }
        let duration = SECOND / i64::from(frame_rate);
        let size = coded_size(self.size);
        let fill = |out: &mut [u8]| nv12::from_frame(frame, size, out);
        let time = self.frames * duration;
        self.transform.push(nv12::size_of(size), fill, time, duration).during("encoding")?;
        self.frames += 1;

        let mut data = Vec::new();
        while let Output::Data(more) = self.transform.pull().during("encoding")? {
            data.extend(more);
        }
        Ok(data)
    }
}

fn configure(
    transform: &mut Transform,
    size: (u32, u32),
    wanted: &H264Encoder,
) -> WindowsResult<()> {
    let frame_rate = wanted.frame_rate;
    transform.set(&CODECAPI_AVLowLatencyMode, true)?;
    let bitrate = match wanted.aim {
        Aim::Bitrate(bitrate) => {
            let mode = eAVEncCommonRateControlMode_UnconstrainedVBR.0 as u32;
            transform.set(&CODECAPI_AVEncCommonRateControlMode, mode)?;
            transform.set(&CODECAPI_AVEncCommonMeanBitRate, bitrate)?;
            bitrate
        }
        Aim::Quality(quality) => {
            let mode = eAVEncCommonRateControlMode_Quality.0 as u32;
            transform.set(&CODECAPI_AVEncCommonRateControlMode, mode)?;
            transform.set(&CODECAPI_AVEncCommonQuality, u32::from(quality))?;
            // The format asks for a number, which then means nothing.
            RECORDED_BITRATE
        }
    };
    transform.set(&CODECAPI_AVEncMPVGOPSize, wanted.key_every)?;
    transform.set(&CODECAPI_AVEncMPVDefaultBPictureCount, 0u32)?;
    transform.set(&CODECAPI_AVEncCommonQualityVsSpeed, 0u32)?;

    // The encoder wants to know what comes out before what goes in.
    let output = transform.video_type(&MFVideoFormat_H264)?;
    describe(&output, size, frame_rate)?;
    // SAFETY: all pointers are valid during the calls.
    unsafe {
        output.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
        output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
    }
    transform.set_output(&output)?;
    let input = transform.video_type(&MFVideoFormat_NV12)?;
    describe(&input, size, frame_rate)?;
    transform.set_input(&input)?;
    transform.start()
}

fn describe(format: &IMFMediaType, size: (u32, u32), frame_rate: u32) -> WindowsResult<()> {
    let (width, height) = coded_size(size);
    // SAFETY: all pointers are valid during the calls.
    unsafe {
        format.SetUINT64(&MF_MT_FRAME_SIZE, pair(width, height))?;
        format.SetUINT64(&MF_MT_FRAME_RATE, pair(frame_rate, 1))?;
        format.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        format.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        format.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        format.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)
    }
}

/// Media Foundation keeps sizes and fractions in one number.
pub fn pair(first: u32, second: u32) -> u64 {
    u64::from(first) << 32 | u64::from(second)
}

/// Whether the first picture in the data can be decoded without earlier ones.
fn has_key_frame(data: &[u8]) -> bool {
    units(data).find(|kind| matches!(kind, 1..=5)) == Some(5)
}

/// The kinds of the units that a stream consists of. Kinds 1 to 5 are pictures, of
/// which 5 is a key frame, 7 and 8 describe the stream.
fn units(data: &[u8]) -> impl Iterator<Item = u8> {
    data.windows(4).filter(|bytes| bytes[..3] == [0, 0, 1]).map(|bytes| bytes[3] & 0x1F)
}

pub fn is_supported() -> bool {
    let settings = H264Settings { bitrate: 1_000_000, frame_rate: 15 };
    Open::new((640, 360), &H264Encoder::new(settings)).is_ok()
}
