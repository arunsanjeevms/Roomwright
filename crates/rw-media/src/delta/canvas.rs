use rw_proto::{MediaPacket, MediaPayload, Patch, ScreenState};

use crate::{Frame, H264Decoder, MediaError, frame::Area, jpeg};

/// What a packet did to the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    Updated,
    /// Something was missed. The picture stays as it was until a complete one
    /// arrives, which the receiver has to ask for.
    NeedsRefresh,
    /// The packet was fine but had no new picture in it.
    Unchanged,
}

/// Rebuilds one stream's picture on the receiving side.
///
/// Packets are treated as hostile: whatever they claim, a canvas never holds more
/// than its pixel limit, and one packet never causes more decoding than that.
pub struct Canvas {
    max_pixels: u32,
    frame: Option<Frame>,
    state: ScreenState,
    next_sequence: Option<u32>,
    /// Whether the picture matches the sender's, so that changes can go on top.
    in_step: bool,
    /// What H.264 packets go on from. There is none after any other picture.
    video: Option<H264Decoder>,
    part: Vec<u8>,
}
