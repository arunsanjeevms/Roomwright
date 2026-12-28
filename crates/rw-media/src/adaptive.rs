//! Chooses between sharp changed tiles and smooth video, whichever suits what is on
//! the screen at the moment.
//!
//! Time is counted as the screen has it: how long it rested, and one step of the
//! film for every picture. A PC or a network that can't keep up needs video the
//! most, and mustn't look like a screen on which little happens.

use std::time::Duration;

use rw_proto::MediaPayload;

use crate::{DeltaEncoder, Frame, H264Encoder, H264Settings, MediaError};

/// How far back the load is remembered.
const MEMORY: Duration = Duration::from_millis(1_200);
/// One large picture isn't a film yet. The load has to stay high for this long.
const PATIENCE: Duration = Duration::from_millis(250);
/// Video goes on for at least this long, so that it doesn't flicker between the two.
const SHORTEST_VIDEO: Duration = Duration::from_secs(3);
/// Once nothing has moved for this long, call [`AdaptiveEncoder::settle`].
pub const SETTLE_AFTER: Duration = Duration::from_millis(700);

/// Encodes one stream. Its payloads must all be sent, in order: after dropping one,
/// pass `force_full` with the next frame.
pub struct AdaptiveEncoder {
    quality: u8,
    tiles: DeltaEncoder,
    /// `None` if the other side can't play video, or this PC can't make it.
    video: Option<Video>,
    /// For how long the stream has been a video.
    playing: Option<Duration>,
    /// For how long tiles have been too large for a film.
    busy: Option<Duration>,
    load: Load,
}

struct Video {
    settings: H264Settings,
    encoder: H264Encoder,
}

impl Video {
    /// Tiles that need clearly more bytes a second than video would.
    fn busy(&self) -> f64 {
        f64::from(self.settings.bitrate) / 8.0 * 1.5
    }

    /// Video that needs so little isn't worth its softer text.
    fn calm(&self) -> f64 {
        self.busy() / 4.0
    }

    /// From one picture of a film to the next.
    fn step(&self) -> Duration {
        Duration::from_secs(1) / self.settings.frame_rate.max(1)
    }
}

/// Bytes per second, where recent ones count more.
#[derive(Default)]
struct Load(f64);

impl Load {
    fn pass(&mut self, time: Duration) {
        self.0 *= (-time.as_secs_f64() / MEMORY.as_secs_f64()).exp();
    }

    fn add(&mut self, bytes: usize) {
        self.0 += bytes as f64 / MEMORY.as_secs_f64();
    }
}

impl AdaptiveEncoder {
    /// Sends only tiles until video is allowed.
    pub fn new(quality: u8) -> Self {
        Self {
            quality,
            tiles: DeltaEncoder::new(),
            video: None,
            playing: None,
            busy: None,
            load: Load::default(),
        }
    }

    /// Allows video, or not any more. New settings start a new video, so don't
    /// change them for small differences.
    pub fn set_video(&mut self, settings: Option<H264Settings>) {
        if self.video.as_ref().map(|video| video.settings) != settings {
            self.video =
                settings.map(|settings| Video { settings, encoder: H264Encoder::new(settings) });
        }
    }

    /// Whether the last payload was a piece of video. Only a key frame, which
    /// `force_full` brings, then helps someone who has missed something.
    pub fn is_video(&self) -> bool {
        self.playing.is_some()
    }

    /// Returns `None` if there is nothing new in this frame. `rested` is for how long
    /// the screen didn't change before it, however long everything else took.
    pub fn encode(
        &mut self,
        frame: &Frame,
        rested: Duration,
        force_full: bool,
    ) -> Result<Option<MediaPayload>, MediaError> {
        let passed = rested + self.video.as_ref().map_or(Duration::ZERO, Video::step);
        self.load.pass(passed);
        for time in [&mut self.playing, &mut self.busy].into_iter().flatten() {
            *time += passed;
        }
        if let Some(playing) = self.playing {
            let calm = self.video.as_ref().is_none_or(|video| self.load.0 < video.calm());
            let is_over = calm && playing > SHORTEST_VIDEO;
            if !is_over && let Some(payload) = self.play(frame, force_full) {
                return Ok(Some(payload));
            }
            return self.settle(frame);
        }
        let payload = self.tiles.encode(frame, self.quality, force_full)?;
        let Some(payload) = payload else { return Ok(None) };
        if !force_full {
            self.load.add(payload.size());
            if self.is_a_film() {
                self.playing = Some(Duration::ZERO);
                self.load = Load::default();
                if let Some(video) = self.play(frame, true) {
                    return Ok(Some(video));
                }
                self.playing = None;
            }
        }
        Ok(Some(payload))
    }

    /// A sharp picture of what has come to rest. Tiles go on from there.
    pub fn settle(&mut self, frame: &Frame) -> Result<Option<MediaPayload>, MediaError> {
        self.playing = None;
        self.busy = None;
        self.load = Load::default();
        self.tiles.encode(frame, self.quality, true)
    }

    fn is_a_film(&mut self) -> bool {
        if self.video.as_ref().is_some_and(|video| self.load.0 > video.busy()) {
            *self.busy.get_or_insert(Duration::ZERO) >= PATIENCE
        } else {
            self.busy = None;
            false
        }
    }

    /// `None` if this PC turns out not to manage it. Tiles always work.
    fn play(&mut self, frame: &Frame, key: bool) -> Option<MediaPayload> {
        let video = self.video.as_mut()?;
        match video.encoder.encode(frame, key) {
            Ok(Some(payload)) => {
                self.load.add(payload.size());
                Some(payload)
            }
            Ok(None) => None,
            Err(error) => {
                tracing::warn!(%error, "no video from now on");
                self.video = None;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use rw_proto::{MediaPacket, StreamId};

    use super::*;
    use crate::{
        Applied, Canvas, H264Support, TestPattern, compare::difference, frame::Area, h264::probe,
    };

    const SIZE: (u32, u32) = (640, 360);
    /// Low enough that the small test pictures count as a film.
    const SETTINGS: H264Settings = H264Settings { bitrate: 1_000_000, frame_rate: 20 };
    const SHARP: f64 = 2.5;

    /// An encoder and someone who watches.
    struct Show {
        encoder: AdaptiveEncoder,
        canvas: Canvas,
        sequence: u32,
    }

    impl Show {
        fn new() -> Self {
            Self {
                encoder: AdaptiveEncoder::new(80),
                canvas: Canvas::new(SIZE.0 * SIZE.1),
                sequence: 0,
            }
        }

        fn watch(&mut self, payload: Option<MediaPayload>) {
            let Some(payload) = payload else { return };
            let (width, height) = (SIZE.0 as u16, SIZE.1 as u16);
            let sequence = self.sequence;
            self.sequence += 1;
            let packet = MediaPacket { stream: StreamId(1), sequence, width, height, payload };
            assert_eq!(self.canvas.apply(&packet).unwrap(), Applied::Updated);
        }

        fn show(&mut self, frame: &Frame) {
            self.show_after(Duration::ZERO, frame);
        }

        /// Shows something new on a screen that rested before.
        fn show_after(&mut self, rested: Duration, frame: &Frame) {
            let payload = self.encoder.encode(frame, rested, false).unwrap();
            self.watch(payload);
        }

        /// How far what is on show is from what it should be. Zero is perfect.
        fn blur(&self, frame: &Frame) -> f64 {
            difference(self.canvas.frame().unwrap(), frame).unwrap().mean
        }
    }

    /// Every pixel changes from one step to the next, as in a film.
    fn film(step: u32) -> Frame {
        let mut frame = Frame::filled(SIZE.0, SIZE.1, [0, 0, 0, 255]).unwrap();
        for (index, pixel) in frame.pixels.chunks_exact_mut(4).enumerate() {
            let (x, y) = (index as u32 % SIZE.0, index as u32 / SIZE.0);
            let wave = |scale: f32, speed: f32| {
                let angle = (x as f32 / scale + y as f32 / 23.0) + step as f32 * speed;
                (angle.sin() * 100.0 + 128.0) as u8
            };
            pixel.copy_from_slice(&[wave(17.0, 0.3), wave(29.0, 0.2), wave(41.0, 0.5), 255]);
        }
        frame
    }

    fn page_with_a_caret(step: u32) -> Frame {
        let mut frame = TestPattern::new(3, SIZE.0, SIZE.1).frame_at(0);
        let shade = if step.is_multiple_of(2) { 0 } else { 255 };
        let caret = Area { x: 100, y: 100, width: 2, height: 16 };
        frame.paste(caret, &[shade, shade, shade, 255].repeat(32));
        frame
    }

    fn can_play() -> bool {
        probe() == H264Support { encode: true, decode: true }
    }

    #[test]
    fn writing_stays_sharp() {
        let mut show = Show::new();
        show.encoder.set_video(Some(SETTINGS));
        for step in 0..60 {
            show.show(&page_with_a_caret(step));
            assert!(!show.encoder.is_video());
        }
        assert!(show.blur(&page_with_a_caret(59)) < SHARP);
    }

    #[test]
    fn turning_pages_is_no_film() {
        let mut show = Show::new();
        show.encoder.set_video(Some(SETTINGS));
        // Everything is new every time, but there is time to read it.
        for page in 0..20 {
            show.show_after(Duration::from_secs(1), &film(page));
            assert!(!show.encoder.is_video());
        }
        assert!(show.blur(&film(19)) < SHARP);
    }

    #[test]
    fn a_film_becomes_a_video_until_it_rests() {
        if !can_play() {
            return;
        }
        let mut show = Show::new();
        show.encoder.set_video(Some(SETTINGS));
        for step in 0..40 {
            show.show(&film(step));
        }
        assert!(show.encoder.is_video());
        let playing = show.blur(&film(39));

        let last = show.encoder.settle(&film(39)).unwrap();
        assert!(matches!(last, Some(MediaPayload::Picture(_))));
        show.watch(last);
        assert!(!show.encoder.is_video());
        assert!(show.blur(&film(39)) < playing);
        // And tiles go on from there.
        let mut changed = film(39);
        changed.paste(Area { x: 0, y: 0, width: 16, height: 16 }, &[255; 16 * 16 * 4]);
        show.show(&changed);
        assert!(!show.encoder.is_video());
    }

    #[test]
    fn a_video_that_calms_down_turns_sharp_again() {
        if !can_play() {
            return;
        }
        let mut show = Show::new();
        show.encoder.set_video(Some(SETTINGS));
        for step in 0..40 {
            show.show(&film(step));
        }
        assert!(show.encoder.is_video());
        for step in 0..120 {
            show.show(&page_with_a_caret(step));
        }
        assert!(!show.encoder.is_video());
        assert!(show.blur(&page_with_a_caret(119)) < SHARP);
    }

    #[test]
    fn without_video_a_film_is_still_shown() {
        let mut show = Show::new();
        for step in 0..30 {
            show.show(&film(step));
            assert!(!show.encoder.is_video());
        }
        assert!(show.blur(&film(29)) < SHARP);
    }

    #[test]
    fn someone_who_joins_late_gets_a_key_frame() {
        if !can_play() {
            return;
        }
        let mut show = Show::new();
        show.encoder.set_video(Some(SETTINGS));
        for step in 0..40 {
            show.show(&film(step));
        }
        let payload = show.encoder.encode(&film(40), Duration::ZERO, true).unwrap();
        assert!(matches!(payload, Some(MediaPayload::H264 { key: true, .. })));
        show.canvas = Canvas::new(SIZE.0 * SIZE.1);
        show.watch(payload);
        show.show(&film(41));
    }
}
