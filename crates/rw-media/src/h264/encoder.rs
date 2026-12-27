use bytes::Bytes;
use rw_proto::MediaPayload;
use windows::{
    Win32::Media::MediaFoundation::{
        CLSID_MSH264EncoderMFT, CODECAPI_AVEncCommonMeanBitRate,
        CODECAPI_AVEncCommonQualityVsSpeed, CODECAPI_AVEncCommonRateControlMode,
        CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize,
        CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVLowLatencyMode, IMFMediaType,
        MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
        MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_YUV_MATRIX,
        MFNominalRange_16_235, MFVideoFormat_H264, MFVideoFormat_NV12,
        MFVideoInterlace_Progressive, MFVideoTransferMatrix_BT709,
        eAVEncCommonRateControlMode_UnconstrainedVBR, eAVEncH264VProfile_Main,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct H264Settings {
    /// Bits per second to aim for. A 1080p desktop needs about four million.
    pub bitrate: u32,
    /// Pictures per second at most. Sending fewer is fine, and uses less than
    /// `bitrate`.
    pub frame_rate: u32,
}

/// Turns frames into an H.264 stream.
///
/// Each stream needs its own encoder. Its payloads must all be sent, in order:
/// after dropping one, ask for a key frame with the next.
pub struct H264Encoder {
    settings: H264Settings,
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
        Self { settings, open: None }
    }

    /// Changes the bitrate from the next frame on, to follow the network. That
    /// frame is a key frame, so don't do this for small differences.
    ///
    /// Windows' encoder accepts a new bitrate while it runs, but measurements show
    /// that it then keeps to the old one. Starting over is what works.
    pub fn set_bitrate(&mut self, bitrate: u32) {
        let bitrate = bitrate.max(1);
        if self.settings.bitrate != bitrate {
            self.settings.bitrate = bitrate;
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
            _ => Open::new(frame.size(), self.settings)?,
        };
        let data = open.encode(frame, force_key, self.settings)?;
        self.open = Some(open);
        Ok((!data.is_empty())
            .then(|| MediaPayload::H264 { key: has_key_frame(&data), data: Bytes::from(data) }))
    }
}

impl Open {
    fn new(size: (u32, u32), settings: H264Settings) -> Result<Self, MediaError> {
        let mut transform = Transform::new(&CLSID_MSH264EncoderMFT)?;
        configure(&mut transform, size, settings).during("setting up the encoder")?;
        Ok(Self { transform, size, frames: 0 })
    }

    fn encode(
        &mut self,
        frame: &Frame,
        force_key: bool,
        settings: H264Settings,
    ) -> Result<Vec<u8>, MediaError> {
        if force_key {
            let request = self.transform.set(&CODECAPI_AVEncVideoForceKeyFrame, 1u32);
            request.during("asking for a key frame")?;
        }
        let duration = SECOND / i64::from(settings.frame_rate.max(1));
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
    settings: H264Settings,
) -> WindowsResult<()> {
    let frame_rate = settings.frame_rate.max(1);
    let mode = eAVEncCommonRateControlMode_UnconstrainedVBR.0 as u32;
    transform.set(&CODECAPI_AVLowLatencyMode, true)?;
    transform.set(&CODECAPI_AVEncCommonRateControlMode, mode)?;
    transform.set(&CODECAPI_AVEncCommonMeanBitRate, settings.bitrate.max(1))?;
    transform.set(&CODECAPI_AVEncMPVGOPSize, frame_rate.saturating_mul(KEY_FRAME_INTERVAL))?;
    transform.set(&CODECAPI_AVEncMPVDefaultBPictureCount, 0u32)?;
    transform.set(&CODECAPI_AVEncCommonQualityVsSpeed, 0u32)?;

    // The encoder wants to know what comes out before what goes in.
    let output = transform.video_type(&MFVideoFormat_H264)?;
    describe(&output, size, frame_rate)?;
    // SAFETY: all pointers are valid during the calls.
    unsafe {
        output.SetUINT32(&MF_MT_AVG_BITRATE, settings.bitrate.max(1))?;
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
    Open::new((640, 360), H264Settings { bitrate: 1_000_000, frame_rate: 15 }).is_ok()
}
