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

fn assert_alike(original: &Frame, received: &Frame, bound: Difference, what: &str) {
    let found = difference(original, received).unwrap();
    assert!(
        found.mean <= bound.mean && found.worst_block <= bound.worst_block,
        "{what}: {found:?} is over {bound:?}"
    );
}

#[test]
fn changed_tiles_rebuild_the_original() {
    for (seed, width, height) in [(1, 1280, 720), (28, 1366, 768), (305, 540, 960)] {
        let mut source = TestPattern::new(seed, width, height).paused();
        let mut scaler = Scaler::new();
        let mut encoder = DeltaEncoder::new();
        let mut link = Link { sequence: 0 };
        let mut canvas = Canvas::new(640 * 640);
        let mut kinds = [0; 2];
        for step in 0..60 {
            let grab = source.next_frame(MonitorChoice::Primary, Duration::ZERO).unwrap();
            let Grab::Frame(screen) = grab else { panic!("step {step} gave no frame") };
            let frame = scaler.fit(&screen, 640, 640).unwrap();
            let payload = encoder.encode(frame, QUALITY, false).unwrap().expect("a change");
            kinds[usize::from(matches!(payload, MediaPayload::Patches(_)))] += 1;
            let applied = canvas.apply(&link.carry(frame, payload)).unwrap();
            assert_eq!(applied, Applied::Updated);
            let what = format!("seed {seed}, step {step}");
            assert_alike(frame, canvas.frame().unwrap(), JPEG_BOUND, &what);
            source.advance(1);
        }
        assert!(kinds[1] > 40, "patches should carry most steps: {kinds:?}");
    }
}

/// The bound is only worth something if a picture that missed one step fails it.
#[test]
fn the_error_bound_notices_a_missed_step() {
    let source = TestPattern::new(1, 640, 360);
    let mut encoder = DeltaEncoder::new();
    let mut link = Link { sequence: 0 };
    let mut canvas = Canvas::new(640 * 360);
    for step in 0..20 {
        let frame = source.frame_at(step);
        let payload = encoder.encode(&frame, QUALITY, false).unwrap().unwrap();
        canvas.apply(&link.carry(&frame, payload)).unwrap();
        let next = difference(&source.frame_at(step + 1), canvas.frame().unwrap()).unwrap();
        assert!(next.worst_block > 3.0 * JPEG_BOUND.worst_block, "step {step}: {next:?}");
    }
}

#[test]
fn a_lost_packet_is_noticed_and_repaired() {
    let source = TestPattern::new(12, 640, 360);
    let mut encoder = DeltaEncoder::new();
    let mut link = Link { sequence: 0 };
    let mut canvas = Canvas::new(640 * 360);
    let mut refresh = false;
    for step in 0..30 {
        let frame = source.frame_at(step);
        let payload = encoder.encode(&frame, QUALITY, refresh).unwrap().unwrap();
        let packet = link.carry(&frame, payload);
        if step % 7 == 3 {
            continue;
        }
        let applied = canvas.apply(&packet).unwrap();
        refresh = applied == Applied::NeedsRefresh;
        assert_eq!(refresh, step % 7 == 4 && step > 0, "step {step}");
        if !refresh {
            assert_alike(&frame, canvas.frame().unwrap(), JPEG_BOUND, &format!("step {step}"));
        }
    }
}

#[test]
fn a_protected_period_shows_as_a_state_and_the_picture_returns() {
    let mut source = TestPattern::new(4, 640, 360).paused().protected_during(3..6);
    let mut encoder = DeltaEncoder::new();
    let mut link = Link { sequence: 0 };
    let mut canvas = Canvas::new(640 * 360);
    for step in 0..9 {
        let grab = source.next_frame(MonitorChoice::Primary, Duration::ZERO).unwrap();
        let frame = source.frame_at(step);
        let payload = match grab {
            Grab::Frame(frame) => encoder.encode(&frame, QUALITY, false).unwrap().unwrap(),
            Grab::Blocked(state) => MediaPayload::State(state),
            Grab::Unchanged => panic!("step {step} should differ"),
        };
        canvas.apply(&link.carry(&frame, payload)).unwrap();
        if (3..6).contains(&step) {
            assert_eq!(canvas.state(), ScreenState::Protected);
        } else {
            assert_eq!(canvas.state(), ScreenState::Live);
            assert_alike(&frame, canvas.frame().unwrap(), JPEG_BOUND, &format!("step {step}"));
        }
        source.advance(1);
    }
}

#[test]
fn video_shows_the_original() {
    if h264::probe() != (H264Support { encode: true, decode: true }) {
        println!("skipped, because this PC has no H.264 support: {:?}", h264::probe());
        return;
    }
    for (seed, width, height) in [(1, 640, 360), (28, 683, 384), (305, 270, 480)] {
        let source = TestPattern::new(seed, width, height);
        let mut encoder = H264Encoder::new(VIDEO);
        let mut link = Link { sequence: 0 };
        let mut canvas = Canvas::new(width * height);
        let mut refresh = false;
        for step in 0..30 {
            let frame = source.frame_at(step);
            let payload = encoder.encode(&frame, refresh).unwrap().expect("no delay");
            assert_eq!(
                matches!(payload, MediaPayload::H264 { key: true, .. }),
                refresh || step == 0
            );
            let packet = link.carry(&frame, payload);
            if step == 11 {
                continue;
            }
            let applied = canvas.apply(&packet).unwrap();
            refresh = applied == Applied::NeedsRefresh;
            assert_eq!(refresh, step == 12, "step {step}");
            if refresh {
                continue;
            }
            let what = format!("seed {seed}, step {step}");
            let shown = canvas.frame().unwrap();
            assert_alike(&frame, shown, VIDEO_BOUND, &what);
            let next = difference(&source.frame_at(step + 1), shown).unwrap();
            assert!(next.worst_block > 2.0 * VIDEO_BOUND.worst_block, "{what}: {next:?}");
        }
    }
}
