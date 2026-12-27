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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TestPattern;

    fn desk() -> Frame {
        TestPattern::new(3, 640, 360).frame_at(0)
    }

    fn with_box(frame: &Frame, x: u32, y: u32, side: u32) -> Frame {
        let mut changed = frame.clone();
        let pixels = [20, 40, 200, 255].repeat((side * side) as usize);
        changed.paste(Area { x, y, width: side, height: side }, &pixels);
        changed
    }

    fn patches(payload: Option<MediaPayload>) -> Vec<Patch> {
        match payload {
            Some(MediaPayload::Patches(patches)) => patches,
            Some(MediaPayload::Picture(_)) => panic!("expected patches, got a complete picture"),
            _ => panic!("expected patches"),
        }
    }

    fn is_picture(payload: &Option<MediaPayload>) -> bool {
        matches!(payload, Some(MediaPayload::Picture(_)))
    }

    #[test]
    fn the_first_frame_is_complete_and_a_still_one_is_not_sent() {
        let mut encoder = DeltaEncoder::new();
        assert!(is_picture(&encoder.encode(&desk(), 60, false).unwrap()));
        assert_eq!(encoder.encode(&desk(), 60, false).unwrap(), None);
        assert!(is_picture(&encoder.encode(&desk(), 60, true).unwrap()));
        assert_eq!(encoder.encode(&desk(), 60, false).unwrap(), None);
    }

    #[test]
    fn a_small_change_is_a_small_patch() {
        let mut encoder = DeltaEncoder::new();
        encoder.encode(&desk(), 60, false).unwrap();
        let found = patches(encoder.encode(&with_box(&desk(), 100, 70, 10), 60, false).unwrap());
        assert_eq!(found.len(), 1);
        let Patch { x, y, width, height, ref jpeg } = found[0];
        assert_eq!((x, y, width, height), (96, 64, 32, 32));
        assert!(jpeg.len() < 1500, "{} bytes", jpeg.len());
    }

    #[test]
    fn a_change_is_only_sent_once() {
        let mut encoder = DeltaEncoder::new();
        encoder.encode(&desk(), 60, false).unwrap();
        let changed = with_box(&desk(), 300, 200, 40);
        assert!(!patches(encoder.encode(&changed, 60, false).unwrap()).is_empty());
        assert_eq!(encoder.encode(&changed, 60, false).unwrap(), None);
    }

    #[test]
    fn a_new_size_or_a_new_screen_is_sent_complete() {
        let mut encoder = DeltaEncoder::new();
        encoder.encode(&desk(), 60, false).unwrap();
        let other = TestPattern::new(90, 640, 360).frame_at(0);
        assert!(is_picture(&encoder.encode(&other, 60, false).unwrap()));
        let smaller = TestPattern::new(90, 320, 180).frame_at(0);
        assert!(is_picture(&encoder.encode(&smaller, 60, false).unwrap()));
    }

    #[test]
    fn patches_never_cost_more_than_the_whole_picture() {
        // A busy half next to a flat one: the changed half holds nearly all the
        // bytes, and cutting it up only adds headers.
        let mut noise = 1u32;
        let mut frame = Frame::filled(256, 256, [128, 128, 128, 255]).unwrap();
        let mut encoder = DeltaEncoder::new();
        for round in 0..6 {
            for pixel in frame.pixels.chunks_exact_mut(4).step_by(2) {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                pixel[..3].copy_from_slice(&noise.to_le_bytes()[1..]);
            }
            let whole = jpeg::encode(&frame, 50).unwrap().len();
            let sent = match encoder.encode(&frame, 50, false).unwrap().unwrap() {
                MediaPayload::Picture(jpeg) => jpeg.len(),
                MediaPayload::Patches(patches) => patches.iter().map(|p| p.jpeg.len()).sum(),
                _ => panic!("unexpected payload"),
            };
            assert!(sent <= whole, "round {round} sent {sent} instead of {whole}");
        }
    }

    #[test]
    fn a_failed_frame_leaves_the_encoder_as_it_was() {
        let mut encoder = DeltaEncoder::new();
        encoder.encode(&desk(), 60, false).unwrap();
        let broken = Frame { width: 640, height: 360, pixels: vec![0; 7] };
        assert!(encoder.encode(&broken, 60, false).is_err());
        assert_eq!(encoder.encode(&desk(), 60, false).unwrap(), None);
    }
}
