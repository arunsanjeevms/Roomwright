use bytes::Bytes;
use rw_proto::{MediaPayload, Patch};

use super::regions::changed_areas;
use crate::{Frame, MediaError, frame::Area, jpeg};

/// Turns frames into payloads that carry only what changed since the last one.
///
/// Each stream needs its own encoder. Its payloads must all be sent, in order:
/// after dropping one, pass `force_full` with the next frame.
#[derive(Default)]
pub struct DeltaEncoder {
    previous: Option<Frame>,
    /// Bytes in the last complete picture, to judge when patches stop paying off.
    full_size: usize,
    part: Vec<u8>,
}

impl DeltaEncoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `None` if nothing changed. A complete picture is sent first, on
    /// request, when the size changes, and whenever patches would cost more.
    pub fn encode(
        &mut self,
        frame: &Frame,
        quality: u8,
        force_full: bool,
    ) -> Result<Option<MediaPayload>, MediaError> {
        frame.check()?;
        let payload = match &self.previous {
            Some(previous) if !force_full && previous.size() == frame.size() => {
                let areas = changed_areas(previous, frame);
                if areas.is_empty() {
                    return Ok(None);
                }
                self.changes(frame, &areas, quality)?
            }
            _ => MediaPayload::Picture(self.full(frame, quality)?),
        };
        self.remember(frame);
        Ok(Some(payload))
    }

    fn changes(
        &mut self,
        frame: &Frame,
        areas: &[Area],
        quality: u8,
    ) -> Result<MediaPayload, MediaError> {
        let changed: u64 = areas.iter().map(|area| area.pixels()).sum();
        if changed * 4 > frame.area().pixels() * 3 {
            return Ok(MediaPayload::Picture(self.full(frame, quality)?));
        }
        let patches = areas
            .iter()
            .map(|area| self.patch(frame, *area, quality))
            .collect::<Result<Vec<_>, _>>()?;
        let size: usize = patches.iter().map(|patch| patch.jpeg.len()).sum();
        // The last complete picture only hints at what this one would cost, so
        // make sure before giving up on the patches.
        if size > self.full_size {
            let full = self.full(frame, quality)?;
            if full.len() < size {
                return Ok(MediaPayload::Picture(full));
            }
        }
        Ok(MediaPayload::Patches(patches))
    }

    fn full(&mut self, frame: &Frame, quality: u8) -> Result<Bytes, MediaError> {
        let jpeg = jpeg::encode(frame, quality)?;
        self.full_size = jpeg.len();
        Ok(jpeg)
    }

    fn patch(&mut self, frame: &Frame, area: Area, quality: u8) -> Result<Patch, MediaError> {
        let too_large = |_| MediaError::TooLarge { width: frame.width, height: frame.height };
        let side = |side| u16::try_from(side).map_err(too_large);
        frame.copy_out(area, &mut self.part);
        Ok(Patch {
            x: side(area.x)?,
            y: side(area.y)?,
            width: side(area.width)?,
            height: side(area.height)?,
            jpeg: jpeg::encode_pixels(&self.part, area.width, area.height, quality)?,
        })
    }

    fn remember(&mut self, frame: &Frame) {
        match &mut self.previous {
            Some(previous) => {
                (previous.width, previous.height) = frame.size();
                previous.pixels.clone_from(&frame.pixels);
            }
            None => self.previous = Some(frame.clone()),
        }
    }
}
