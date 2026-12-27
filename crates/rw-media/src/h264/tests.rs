use proptest::prelude::*;
use rw_proto::MediaPayload;

use super::*;
use crate::{Frame, MediaError, TestPattern, compare::difference};

const SETTINGS: H264Settings = H264Settings { bitrate: 1_000_000, frame_rate: 15 };
const SIZE: (u32, u32) = (320, 180);

/// Explains itself on PCs where there is nothing to test.
fn is_supported() -> bool {
    let supported = probe() == H264Support { encode: true, decode: true };
    if !supported {
        println!("skipped, because this PC has no H.264 support: {:?}", probe());
    }
    supported
}

fn encode(encoder: &mut H264Encoder, frame: &Frame, force_key: bool) -> (bool, Vec<u8>) {
    match encoder.encode(frame, force_key).unwrap() {
        Some(MediaPayload::H264 { key, data }) => (key, data.to_vec()),
        other => panic!("expected H.264, not {other:?}"),
    }
}

/// A stream with key frames at the steps in `keys`, besides the first.
fn stream(length: u64, keys: &[u64]) -> (Vec<Frame>, Vec<Vec<u8>>) {
    let source = TestPattern::new(7, SIZE.0, SIZE.1);
    let mut encoder = H264Encoder::new(SETTINGS);
    let frames: Vec<Frame> = (0..length).map(|step| source.frame_at(step)).collect();
    let packets = frames.iter().zip(0..).map(|(frame, step)| {
        let (key, data) = encode(&mut encoder, frame, keys.contains(&step));
        assert_eq!(key, step == 0 || keys.contains(&step), "step {step}");
        data
    });
    let packets = packets.collect();
    (frames, packets)
}

#[test]
fn probing_twice_gives_one_answer() {
    assert_eq!(probe(), probe());
}
