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
