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

impl Canvas {
    /// Larger pictures are refused. Ask for no more than was requested from the
    /// sender: a wall of canvases each holding a 4K picture needs gigabytes.
    pub fn new(max_pixels: u32) -> Self {
        Self {
            max_pixels,
            frame: None,
            state: ScreenState::Live,
            next_sequence: None,
            in_step: false,
            video: None,
            part: Vec::new(),
        }
    }

    /// The latest picture. It stays available while the screen is blocked, so
    /// look at `state` before showing it.
    pub fn frame(&self) -> Option<&Frame> {
        self.frame.as_ref()
    }

    pub fn state(&self) -> ScreenState {
        self.state
    }

    /// Applies one packet of this canvas's stream. After an error the picture
    /// can't be trusted, and only a complete one is accepted next.
    pub fn apply(&mut self, packet: &MediaPacket) -> Result<Applied, MediaError> {
        let expected = self.next_sequence.replace(packet.sequence.wrapping_add(1));
        let missed = expected.is_some_and(|expected| expected != packet.sequence);
        let was_in_step = std::mem::take(&mut self.in_step) && !missed;
        let size = (u32::from(packet.width), u32::from(packet.height));
        if !was_in_step {
            self.video = None;
        }

        let applied = match &packet.payload {
            MediaPayload::Picture(jpeg) => self.replace(jpeg, size)?,
            MediaPayload::Patches(patches) => {
                if !was_in_step || self.video.is_some() {
                    return Ok(Applied::NeedsRefresh);
                }
                self.patch(patches, size)?
            }
            MediaPayload::State(state) => {
                self.state = *state;
                self.in_step = was_in_step;
                return Ok(if missed { Applied::NeedsRefresh } else { Applied::Unchanged });
            }
            MediaPayload::H264 { key, data } => self.play(*key, data, size)?,
        };
        self.in_step = applied != Applied::NeedsRefresh;
        self.state = ScreenState::Live;
        Ok(applied)
    }
}
