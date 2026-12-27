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

    fn replace(&mut self, jpeg: &[u8], (width, height): (u32, u32)) -> Result<Applied, MediaError> {
        self.check_limit(width, height)?;
        jpeg::decode_sized(jpeg, (width, height), &mut self.part)?;
        self.show(width, height);
        self.video = None;
        Ok(Applied::Updated)
    }

    fn check_limit(&self, width: u32, height: u32) -> Result<(), MediaError> {
        if u64::from(width) * u64::from(height) > u64::from(self.max_pixels) {
            return Err(MediaError::TooLarge { width, height });
        }
        Ok(())
    }

    /// A decoder that gave no picture is dropped, because the rest of its stream
    /// would give none either.
    fn play(&mut self, key: bool, data: &[u8], size: (u32, u32)) -> Result<Applied, MediaError> {
        self.check_limit(size.0, size.1)?;
        let mut video = match self.video.take() {
            Some(video) if video.size() == size => video,
            _ if key => H264Decoder::new(size.0, size.1)?,
            _ => return Ok(Applied::NeedsRefresh),
        };
        let picture = video.decode(data)?;
        // Every packet carries a picture. Without one, the stream is no use.
        let Some(picture) = picture else {
            return Ok(Applied::NeedsRefresh);
        };
        self.video = Some(video);
        self.frame = Some(picture);
        Ok(Applied::Updated)
    }

    /// Swaps in the picture just decoded. A failed decode never gets this far, so
    /// the last good picture stays whole.
    fn show(&mut self, width: u32, height: u32) {
        let decoded = std::mem::take(&mut self.part);
        let previous = self.frame.replace(Frame { width, height, pixels: decoded });
        self.part = previous.map(|frame| frame.pixels).unwrap_or_default();
    }

    fn patch(&mut self, patches: &[Patch], size: (u32, u32)) -> Result<Applied, MediaError> {
        let Some(frame) = self.frame.as_mut().filter(|frame| frame.size() == size) else {
            return Ok(Applied::NeedsRefresh);
        };
        let mut budget = frame.area().pixels();
        for patch in patches {
            let area = area_of(patch);
            if !area.is_inside(frame.width, frame.height) {
                return Err(MediaError::PatchOutside);
            }
            // Honest patches never overlap. Without this check, a small packet
            // could keep the receiver decoding for minutes.
            budget = budget.checked_sub(area.pixels()).ok_or(MediaError::TooManyPatches)?;
        }
        for patch in patches {
            let area = area_of(patch);
            jpeg::decode_sized(&patch.jpeg, (area.width, area.height), &mut self.part)?;
            frame.paste(area, &self.part);
        }
        Ok(if patches.is_empty() { Applied::Unchanged } else { Applied::Updated })
    }
}

fn area_of(patch: &Patch) -> Area {
    let [x, y, width, height] = [patch.x, patch.y, patch.width, patch.height].map(u32::from);
    Area { x, y, width, height }
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;
    use proptest::prelude::*;
    use rw_proto::StreamId;

    use super::*;
    use crate::{H264Encoder, H264Settings, H264Support, TestPattern, h264::probe};

    const LIMIT: u32 = 200 * 100;
    const GREY: [u8; 4] = [128, 128, 128, 255];
    const WHITE: [u8; 4] = [255; 4];

    fn jpeg(width: u32, height: u32, colour: [u8; 4]) -> Bytes {
        jpeg::encode(&Frame::filled(width, height, colour).unwrap(), 90).unwrap()
    }

    fn packet(sequence: u32, (width, height): (u16, u16), payload: MediaPayload) -> MediaPacket {
        MediaPacket { stream: StreamId(1), sequence, width, height, payload }
    }

    fn picture(sequence: u32) -> MediaPacket {
        packet(sequence, (200, 100), MediaPayload::Picture(jpeg(200, 100, GREY)))
    }

    fn patch(x: u16, y: u16, width: u16, height: u16) -> Patch {
        let jpeg = jpeg(u32::from(width).max(1), u32::from(height).max(1), WHITE);
        Patch { x, y, width, height, jpeg }
    }

    fn patches(sequence: u32, patches: Vec<Patch>) -> MediaPacket {
        packet(sequence, (200, 100), MediaPayload::Patches(patches))
    }

    fn state(sequence: u32, state: ScreenState) -> MediaPacket {
        packet(sequence, (200, 100), MediaPayload::State(state))
    }

    fn started() -> Canvas {
        let mut canvas = Canvas::new(LIMIT);
        assert_eq!(canvas.apply(&picture(0)).unwrap(), Applied::Updated);
        canvas
    }

    fn pixel(canvas: &Canvas, x: usize, y: usize) -> u8 {
        let frame = canvas.frame().unwrap();
        frame.pixels[(y * frame.width as usize + x) * 4]
    }

    #[test]
    fn a_patch_changes_only_its_own_place() {
        let mut canvas = started();
        let result = canvas.apply(&patches(1, vec![patch(32, 16, 8, 4)]));
        assert_eq!(result.unwrap(), Applied::Updated);
        for (x, y, white) in [(32, 16, true), (39, 19, true), (31, 16, false), (40, 19, false)] {
            assert_eq!(pixel(&canvas, x, y) > 200, white, "pixel {x},{y}");
        }
        assert!(pixel(&canvas, 32, 15) < 200 && pixel(&canvas, 39, 20) < 200);
    }

    #[test]
    fn patches_need_a_picture_to_go_on() {
        let mut canvas = Canvas::new(LIMIT);
        let early = canvas.apply(&patches(0, vec![patch(0, 0, 8, 8)])).unwrap();
        assert_eq!(early, Applied::NeedsRefresh);
        assert!(canvas.frame().is_none());
    }

    #[test]
    fn after_a_gap_only_a_complete_picture_helps() {
        let mut canvas = started();
        for sequence in [2, 3, 4] {
            let result = canvas.apply(&patches(sequence, vec![patch(0, 0, 8, 8)])).unwrap();
            assert_eq!(result, Applied::NeedsRefresh);
        }
        assert!(pixel(&canvas, 0, 0) < 200, "a patch was drawn on a stale picture");
        assert_eq!(canvas.apply(&picture(9)).unwrap(), Applied::Updated);
        let result = canvas.apply(&patches(10, vec![patch(0, 0, 8, 8)])).unwrap();
        assert_eq!(result, Applied::Updated);
    }

    #[test]
    fn a_repeated_packet_counts_as_out_of_step() {
        let mut canvas = started();
        assert_eq!(canvas.apply(&patches(1, vec![])).unwrap(), Applied::Unchanged);
        assert_eq!(canvas.apply(&patches(1, vec![])).unwrap(), Applied::NeedsRefresh);
    }

    #[test]
    fn sequence_numbers_may_wrap_around() {
        let mut canvas = Canvas::new(LIMIT);
        canvas.apply(&picture(u32::MAX)).unwrap();
        let result = canvas.apply(&patches(0, vec![patch(0, 0, 8, 8)])).unwrap();
        assert_eq!(result, Applied::Updated);
    }

    #[test]
    fn a_protected_screen_interrupts_without_losing_the_picture() {
        let mut canvas = started();
        let blocked = canvas.apply(&state(1, ScreenState::Protected)).unwrap();
        assert_eq!((blocked, canvas.state()), (Applied::Unchanged, ScreenState::Protected));
        let resumed = canvas.apply(&patches(2, vec![patch(0, 0, 8, 8)])).unwrap();
        assert_eq!((resumed, canvas.state()), (Applied::Updated, ScreenState::Live));
    }

    #[test]
    fn a_gap_before_a_state_is_reported_too() {
        let mut canvas = started();
        let missed = canvas.apply(&state(5, ScreenState::Protected)).unwrap();
        assert_eq!((missed, canvas.state()), (Applied::NeedsRefresh, ScreenState::Protected));
        assert_eq!(canvas.apply(&patches(6, vec![])).unwrap(), Applied::NeedsRefresh);

        let mut fresh = Canvas::new(LIMIT);
        let first = fresh.apply(&state(7, ScreenState::NoUser)).unwrap();
        assert_eq!(first, Applied::Unchanged, "joining late is not a gap");
    }

    #[test]
    fn patches_outside_the_picture_are_errors() {
        let outside = [
            patch(193, 0, 8, 8),
            patch(0, 93, 8, 8),
            patch(u16::MAX, u16::MAX, 8, 8),
            patch(0, 0, 0, 8),
            patch(0, 0, 8, 0),
        ];
        for bad in outside {
            let mut canvas = started();
            let result = canvas.apply(&patches(1, vec![patch(0, 0, 8, 8), bad]));
            assert!(matches!(result, Err(MediaError::PatchOutside)));
            assert!(pixel(&canvas, 0, 0) < 200, "checked before anything is drawn");
            assert_eq!(canvas.apply(&patches(2, vec![])).unwrap(), Applied::NeedsRefresh);
        }
    }

    #[test]
    fn one_packet_cannot_ask_for_endless_decoding() {
        let mut canvas = started();
        let pile = vec![patch(0, 0, 200, 100); 2];
        assert!(matches!(canvas.apply(&patches(1, pile)), Err(MediaError::TooManyPatches)));
    }

    #[test]
    fn a_patch_must_be_the_size_it_claims() {
        let mut canvas = started();
        let mut lying = patch(0, 0, 8, 8);
        lying.jpeg = jpeg(16, 16, WHITE);
        let result = canvas.apply(&patches(1, vec![lying]));
        assert!(matches!(result, Err(MediaError::TooLarge { .. } | MediaError::WrongSize { .. })));
    }

    #[test]
    fn patches_for_another_size_need_a_refresh() {
        let mut canvas = started();
        let other = packet(1, (100, 100), MediaPayload::Patches(vec![patch(0, 0, 8, 8)]));
        assert_eq!(canvas.apply(&other).unwrap(), Applied::NeedsRefresh);
    }

    #[test]
    fn a_bad_picture_leaves_the_last_good_one_whole() {
        let mut canvas = started();
        let cut_short = jpeg(150, 90, WHITE).slice(..700);
        assert!(canvas.apply(&packet(1, (150, 90), MediaPayload::Picture(cut_short))).is_err());
        let huge = packet(2, (201, 100), MediaPayload::Picture(jpeg(201, 100, WHITE)));
        assert!(matches!(canvas.apply(&huge), Err(MediaError::TooLarge { .. })));

        let frame = canvas.frame().unwrap();
        assert_eq!(frame.size(), (200, 100));
        assert!(frame.check().is_ok() && pixel(&canvas, 199, 99) < 200);
        assert_eq!(canvas.apply(&patches(3, vec![])).unwrap(), Applied::NeedsRefresh);
    }

    /// Packets of a small video, the first of which is a key frame.
    fn video(length: u64) -> Vec<MediaPayload> {
        let source = TestPattern::new(3, 200, 100);
        let settings = H264Settings { bitrate: 1_000_000, frame_rate: 15 };
        let mut encoder = H264Encoder::new(settings);
        let frames = (0..length).map(|step| source.frame_at(step));
        frames.map(|frame| encoder.encode(&frame, false).unwrap().unwrap()).collect()
    }

    fn has_video() -> bool {
        let supported = probe() == H264Support { encode: true, decode: true };
        if !supported {
            println!("skipped, because this PC has no H.264 support");
        }
        supported
    }

    #[test]
    fn video_follows_the_same_rules_as_patches() {
        if !has_video() {
            return;
        }
        let mut canvas = started();
        let mut sequence = 0;
        let mut apply = |canvas: &mut Canvas, skip: u32, payload: &MediaPayload| {
            sequence += 1 + skip;
            canvas.apply(&packet(sequence, (200, 100), payload.clone())).unwrap()
        };
        let video = video(5);
        assert_eq!(apply(&mut canvas, 0, &video[1]), Applied::NeedsRefresh, "no key frame yet");
        for payload in &video[..3] {
            assert_eq!(apply(&mut canvas, 0, payload), Applied::Updated);
        }
        let blocked = MediaPayload::State(ScreenState::Protected);
        assert_eq!(apply(&mut canvas, 0, &blocked), Applied::Unchanged);
        assert_eq!(apply(&mut canvas, 0, &video[3]), Applied::Updated, "a pause is no gap");
        assert_eq!(apply(&mut canvas, 1, &video[4]), Applied::NeedsRefresh, "after a gap");
        assert_eq!(apply(&mut canvas, 0, &video[0]), Applied::Updated, "a key frame repairs it");
    }

    #[test]
    fn video_and_pictures_do_not_mix() {
        if !has_video() {
            return;
        }
        let video = video(2);
        let mut canvas = Canvas::new(LIMIT);
        canvas.apply(&packet(0, (200, 100), video[0].clone())).unwrap();
        let onto_video = canvas.apply(&patches(1, vec![patch(0, 0, 8, 8)])).unwrap();
        assert_eq!(onto_video, Applied::NeedsRefresh);

        let mut canvas = started();
        canvas.apply(&packet(1, (200, 100), video[0].clone())).unwrap();
        canvas.apply(&picture(2)).unwrap();
        let onto_picture = canvas.apply(&packet(3, (200, 100), video[1].clone())).unwrap();
        assert_eq!(onto_picture, Applied::NeedsRefresh);
    }

    #[test]
    fn bad_video_leaves_the_last_good_picture() {
        if !has_video() {
            return;
        }
        let good = video(1).remove(0);
        for (size, limit) in [((400, 100), 400 * 100), ((200, 100), 200 * 100 - 1)] {
            let mut canvas = Canvas::new(limit);
            let grey = jpeg(100, 100, GREY);
            canvas.apply(&packet(0, (100, 100), MediaPayload::Picture(grey))).unwrap();
            assert!(canvas.apply(&packet(1, size, good.clone())).is_err(), "{size:?}");
            assert_eq!(canvas.frame().unwrap().size(), (100, 100));
            let next = canvas.apply(&patches(2, vec![])).unwrap();
            assert_eq!(next, Applied::NeedsRefresh);
        }
    }

    fn any_jpeg() -> impl Strategy<Value = Bytes> {
        let honest = (1u32..40, 1u32..40).prop_map(|(width, height)| jpeg(width, height, WHITE));
        let damaged = (honest.clone(), any::<prop::sample::Index>(), any::<u8>()).prop_map(
            |(jpeg, place, value)| {
                let mut bytes = jpeg.to_vec();
                let place = place.index(bytes.len());
                bytes[place] = value;
                bytes.into()
            },
        );
        let noise = prop::collection::vec(any::<u8>(), 0..64).prop_map(Bytes::from);
        prop_oneof![4 => honest, 2 => damaged, 1 => noise]
    }

    fn any_patch() -> impl Strategy<Value = Patch> {
        let place = prop_oneof![3 => 0u16..48, 1 => any::<u16>()];
        let honest = (place.clone(), place.clone(), 1u16..24, 1u16..24)
            .prop_map(|(x, y, width, height)| patch(x, y, width, height));
        let wild = (place.clone(), place.clone(), place.clone(), place, any_jpeg())
            .prop_map(|(x, y, width, height, jpeg)| Patch { x, y, width, height, jpeg });
        prop_oneof![3 => honest, 1 => wild]
    }

    fn any_payload() -> impl Strategy<Value = MediaPayload> {
        let state = prop::sample::select(vec![ScreenState::Live, ScreenState::Protected]);
        prop_oneof![
            2 => any_jpeg().prop_map(MediaPayload::Picture),
            5 => prop::collection::vec(any_patch(), 0..4).prop_map(MediaPayload::Patches),
            1 => state.prop_map(MediaPayload::State),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        /// Whatever arrives, the canvas holds a valid picture within its limit, and
        /// never builds on one that is out of step.
        #[test]
        fn hostile_packets_are_survived(
            input in prop::collection::vec((any_payload(), prop::bool::weighted(0.1), any::<bool>()), 1..12),
        ) {
            let start = Frame::filled(48, 48, GREY).unwrap();
            let start = MediaPayload::Picture(jpeg::encode(&start, 90).unwrap());
            let mut canvas = Canvas::new(48 * 48);
            canvas.apply(&packet(0, (48, 48), start)).unwrap();
            let mut sequence = 0u32;
            let mut in_step = true;
            for (payload, skip, honest_size) in input {
                sequence += if skip { 2 } else { 1 };
                in_step &= !skip;
                let size = match &payload {
                    MediaPayload::Picture(bytes) if honest_size => match jpeg::decode(bytes, u32::MAX) {
                        Ok(frame) => (frame.width as u16, frame.height as u16),
                        Err(_) => (40, 40),
                    },
                    _ => canvas.frame().map_or((48, 48), |f| (f.width as u16, f.height as u16)),
                };
                let result = canvas.apply(&packet(sequence, size, payload.clone()));

                let frame = canvas.frame().expect("a picture was sent first");
                prop_assert!(frame.check().is_ok());
                prop_assert!(frame.area().pixels() <= 48 * 48);
                if matches!(payload, MediaPayload::Patches(_)) && !in_step {
                    prop_assert_eq!(result.as_ref().ok(), Some(&Applied::NeedsRefresh));
                }
                in_step = match result {
                    Ok(Applied::Updated) => true,
                    Ok(Applied::Unchanged) => in_step,
                    Ok(Applied::NeedsRefresh) | Err(_) => false,
                };
            }
        }
    }
}
