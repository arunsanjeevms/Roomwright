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

#[test]
fn every_packet_gives_its_own_picture_at_any_size() {
    if !is_supported() {
        return;
    }
    for (width, height) in [SIZE, (321, 181), (200, 360), (64, 64), (33, 17), (1, 1)] {
        let source = TestPattern::new(7, width, height);
        let mut encoder = H264Encoder::new(SETTINGS);
        let mut decoder = H264Decoder::new(width, height).unwrap();
        for step in 0..6 {
            let frame = source.frame_at(step);
            let (_, data) = encode(&mut encoder, &frame, false);
            let back = decoder.decode(&data).unwrap().expect("a picture without delay");
            assert_eq!(back.size(), (width, height));
            if width >= 200 {
                let found = difference(&frame, &back).unwrap();
                assert!(found.mean < 2.5, "{width}x{height}, step {step}: {found:?}");
            }
        }
    }
}

#[test]
fn anyone_can_join_at_a_key_frame() {
    if !is_supported() {
        return;
    }
    let (frames, packets) = stream(10, &[4]);
    let mut late = H264Decoder::new(SIZE.0, SIZE.1).unwrap();
    for (frame, packet) in frames.iter().zip(&packets).skip(4) {
        let back = late.decode(packet).unwrap().expect("a picture");
        assert!(difference(frame, &back).unwrap().mean < 2.5);
    }
}

#[test]
fn a_new_frame_size_starts_a_new_stream() {
    if !is_supported() {
        return;
    }
    let mut encoder = H264Encoder::new(SETTINGS);
    for (width, height) in [(320, 180), (180, 320), (320, 180)] {
        let frame = TestPattern::new(1, width, height).frame_at(0);
        let (key, data) = encode(&mut encoder, &frame, false);
        assert!(key);
        let back = H264Decoder::new(width, height).unwrap().decode(&data).unwrap();
        assert_eq!(back.unwrap().size(), (width, height));
        assert!(!encode(&mut encoder, &frame, false).0);
    }
}
