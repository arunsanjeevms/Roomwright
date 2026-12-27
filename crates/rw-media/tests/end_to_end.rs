//! Pictures from a made-up desktop go through the encoders, the wire format and
//! the receiving canvas, and must still look like the original.

use std::time::Duration;

use rw_media::{
    Applied, Canvas, DeltaEncoder, Frame, Grab, H264Encoder, H264Settings, H264Support, Scaler,
    ScreenSource, TestPattern,
    compare::{Difference, difference},
    h264,
};
use rw_proto::{MediaPacket, MediaPayload, MonitorChoice, ScreenState, StreamId};

const QUALITY: u8 = 75;

/// How far a received picture may be from the original, out of 255. The first is
/// about what a careful eye can see, the second allows for the soft edges JPEG
/// gives large letters.
const JPEG_BOUND: Difference = Difference { mean: 2.0, worst_block: 16.0 };

/// H.264 at `VIDEO` comes as close as JPEG.
const VIDEO_BOUND: Difference = JPEG_BOUND;
const VIDEO: H264Settings = H264Settings { bitrate: 2_000_000, frame_rate: 15 };

struct Link {
    sequence: u32,
}

impl Link {
    /// Wraps a payload the way the student client does, and unpacks it the way
    /// the console does.
    fn carry(&mut self, frame: &Frame, payload: MediaPayload) -> MediaPacket {
        let packet = MediaPacket {
            stream: StreamId(1),
            sequence: self.sequence,
            width: frame.width as u16,
            height: frame.height as u16,
            payload,
        };
        self.sequence += 1;
        rw_proto::decode(&rw_proto::encode(&packet).unwrap()).unwrap()
    }
}
