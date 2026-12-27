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

#[test]
fn the_bitrate_can_change_on_the_way() {
    if !is_supported() {
        return;
    }
    // Noise is as hard to compress as it gets, so the bitrate decides.
    let mut seed = 1u32;
    let mut noise = || {
        let mut frame = Frame::filled(SIZE.0, SIZE.1, [0, 0, 0, 255]).unwrap();
        for pixel in frame.pixels.chunks_exact_mut(4) {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            pixel[..3].fill((seed >> 24) as u8);
        }
        frame
    };
    let mut encoder = H264Encoder::new(H264Settings { bitrate: 8_000_000, ..SETTINGS });
    let mut bytes = |encoder: &mut H264Encoder| -> usize {
        (0..30).map(|_| encode(encoder, &noise(), false).1.len()).skip(15).sum()
    };
    let high = bytes(&mut encoder);
    encoder.set_bitrate(1_000_000);
    let low = bytes(&mut encoder);
    assert!(low * 3 < high, "{high} bytes became {low}");
}

/// The size is known before a picture is asked for, so a small packet can't claim
/// a huge amount of memory for it.
#[test]
fn a_stream_of_another_size_is_refused() {
    if !is_supported() {
        return;
    }
    let (_, packets) = stream(1, &[]);
    for (width, height) in [(1920, 1080), (160, 90), (320, 240)] {
        let result = H264Decoder::new(width, height).unwrap().decode(&packets[0]);
        assert!(matches!(result, Err(MediaError::WrongSize { .. })), "{result:?}");
    }
}

#[test]
fn a_size_no_codec_can_handle_is_an_error() {
    if !is_supported() {
        return;
    }
    assert!(H264Decoder::new(60_000, 60_000).is_err());
    let wide = Frame::filled(20_000, 64, [0, 0, 0, 255]).unwrap();
    let mut encoder = H264Encoder::new(SETTINGS);
    assert!(encoder.encode(&wide, false).is_err());
    let fine = Frame::filled(64, 64, [0, 0, 0, 255]).unwrap();
    assert!(encoder.encode(&fine, false).unwrap().is_some(), "it recovers");
}

#[test]
fn codecs_can_move_between_threads() {
    if !is_supported() {
        return;
    }
    let source = TestPattern::new(7, SIZE.0, SIZE.1);
    let mut codecs = (H264Encoder::new(SETTINGS), H264Decoder::new(SIZE.0, SIZE.1).unwrap());
    for step in 0..4 {
        let frame = source.frame_at(step);
        let work = move || {
            let (_, data) = encode(&mut codecs.0, &frame, false);
            assert!(codecs.1.decode(&data).unwrap().is_some());
            codecs
        };
        codecs = std::thread::spawn(work).join().unwrap();
    }
}

proptest! {
    // Each case opens a decoder, which takes a few milliseconds.
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn hostile_streams_are_survived(
        damage in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 0..12),
        cut in any::<prop::sample::Index>(),
        noise in prop::collection::vec(any::<u8>(), 0..200),
        start in 0usize..3,
    ) {
        if probe().decode && probe().encode {
            let (_, mut packets) = stream(5, &[]);
            for (place, value) in damage {
                let packet = place.index(packets.len());
                let byte = place.index(packets[packet].len());
                packets[packet][byte] = value;
            }
            let last = packets.last_mut().unwrap();
            last.truncate(cut.index(last.len()));
            packets.push(noise);
            let mut decoder = H264Decoder::new(SIZE.0, SIZE.1).unwrap();
            for packet in packets.iter().skip(start) {
                match decoder.decode(packet) {
                    Ok(Some(frame)) => prop_assert!(frame.check().is_ok() && frame.size() == SIZE),
                    // The receiver gives up on the stream here as well.
                    Ok(None) | Err(_) => break,
                }
            }
        }
    }
}
