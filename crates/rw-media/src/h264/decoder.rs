use std::{
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::Media::MediaFoundation::{
        CLSID_MSH264DecoderMFT, CODECAPI_AVLowLatencyMode, IMFMediaType, MF_MT_FRAME_SIZE,
        MF_MT_INTERLACE_MODE, MF_MT_SUBTYPE, MFVideoFormat_H264, MFVideoFormat_NV12,
        MFVideoInterlace_Progressive,
    },
    core::Result as WindowsResult,
};

use super::{
    coded_size,
    encoder::pair,
    nv12,
    transform::{Output, Transform},
};
use crate::{Frame, MediaError, error::During};

/// H.264 works in blocks of this many pixels, so pictures come out this much
/// larger than they are.
const BLOCK: u32 = 16;
/// How many answers one packet may cause. An honest one gives a new format and a
/// picture.
const MOST_ANSWERS: usize = 8;
/// How long to wait for a picture. Damaged streams never give one, so this also
/// limits how much time they can waste.
const PICTURE_LIMIT: Duration = Duration::from_millis(20);
const FIRST_PICTURE_LIMIT: Duration = Duration::from_millis(200);

/// Turns an H.264 stream back into frames of one size.
pub struct H264Decoder {
    transform: Transform,
    size: (u32, u32),
    /// The size of the pictures that come out.
    stored: (u32, u32),
    packets: i64,
}
