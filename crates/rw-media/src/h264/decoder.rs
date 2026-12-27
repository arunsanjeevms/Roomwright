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

impl H264Decoder {
    /// Expects a stream of frames of this size, and refuses any other. It has to
    /// start with a key frame.
    pub fn new(width: u32, height: u32) -> Result<Self, MediaError> {
        let size = (width, height);
        let coded = coded_size(size);
        let mut transform = Transform::new(&CLSID_MSH264DecoderMFT)?;
        configure(&mut transform, coded).during("setting up the decoder")?;
        let mut decoder = Self { transform, size, stored: coded, packets: 0 };
        decoder.accept_format()?;
        decoder.transform.start().during("setting up the decoder")?;
        Ok(decoder)
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Returns the newest picture. `None` means that the data held no complete one,
    /// which an honest stream never does.
    /// After an error, start over with a new decoder and a key frame.
    pub fn decode(&mut self, data: &[u8]) -> Result<Option<Frame>, MediaError> {
        if data.is_empty() {
            return Ok(None);
        }
        let fill = |out: &mut [u8]| out.copy_from_slice(data);
        self.transform.push(data.len(), fill, self.packets, 1).during("decoding")?;
        self.packets += 1;

        let mut picture = self.newest()?;
        // Part of the work happens in the background, above all for the first
        // packet. On a busy PC the decoder then says "nothing yet" a few
        // milliseconds too early.
        let limit = if self.packets == 1 { FIRST_PICTURE_LIMIT } else { PICTURE_LIMIT };
        let began = Instant::now();
        while picture.is_none() && began.elapsed() < limit {
            thread::sleep(Duration::from_micros(500));
            picture = self.newest()?;
        }
        picture.map(|picture| self.to_frame(&picture)).transpose()
    }
}
