//! IMA ADPCM: four bits for each sample instead of sixteen.
//!
//! It is as old as the first sound cards, takes next to no time, and speech stays clear.
//! Every packet carries the state that it starts from, so each can be read alone.

use super::{Moment, SAMPLES};

/// Bytes in every packet: the first sample, the step, and half a byte for each sample.
pub const PACKET: usize = 3 + SAMPLES / 2;

const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const MOVES: [i8; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
const SIGN: u8 = 8;

/// What both sides know after each sample.
#[derive(Clone, Copy, Default)]
struct State {
    sample: i32,
    step: u8,
}

impl State {
    /// Moves on by a code, the way the other side will.
    fn follow(&mut self, code: u8) -> i16 {
        let step = STEPS[usize::from(self.step)];
        let part = |bit: u8, shift: u32| if code & bit == 0 { 0 } else { step >> shift };
        let change = part(4, 0) + part(2, 1) + part(1, 2) + (step >> 3);
        let change = if code & SIGN == 0 { change } else { -change };
        self.sample = (self.sample + change).clamp(i32::from(i16::MIN), i32::from(i16::MAX));
        let moved = self.step.saturating_add_signed(MOVES[usize::from(code & 7)]);
        self.step = moved.min(STEPS.len() as u8 - 1);
        self.sample as i16
    }

    fn code(&self, sample: i16) -> u8 {
        let step = STEPS[usize::from(self.step)];
        let difference = i32::from(sample) - self.sample;
        let share = (difference.abs() * 4 / step).min(7) as u8;
        if difference < 0 { share | SIGN } else { share }
    }
}

#[derive(Default)]
pub struct Encoder(State);

impl Encoder {
    pub fn encode(&mut self, moment: &Moment) -> Vec<u8> {
        let mut packet = Vec::with_capacity(PACKET);
        packet.extend_from_slice(&moment[0].to_le_bytes());
        packet.push(self.0.step);
        self.0.sample = i32::from(moment[0]);
        let mut code = |sample: i16| {
            let code = self.0.code(sample);
            self.0.follow(code);
            code
        };
        packet.extend(moment.as_chunks::<2>().0.iter().map(|[a, b]| code(*a) | code(*b) << 4));
        packet
    }
}

/// `None` if this isn't a packet.
pub fn decode(packet: &[u8]) -> Option<Moment> {
    let packet: &[u8; PACKET] = packet.try_into().ok()?;
    let [low, high, step, codes @ ..] = packet;
    if usize::from(*step) >= STEPS.len() {
        return None;
    }
    let sample = i32::from(i16::from_le_bytes([*low, *high]));
    let mut state = State { sample, step: *step };
    Some(std::array::from_fn(|at| {
        state.follow(if at % 2 == 0 { codes[at / 2] & 15 } else { codes[at / 2] >> 4 })
    }))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{
        super::{SILENCE, Tone},
        *,
    };

    /// How much louder the sound is than what was added to it, in decibels.
    fn clearness(before: &[Moment], after: &[Moment]) -> f64 {
        let samples = |moments: &[Moment]| moments.concat().into_iter().map(f64::from);
        let sound: f64 = samples(before).map(|sample| sample * sample).sum();
        let noise: f64 = samples(before).zip(samples(after)).map(|(a, b)| (a - b) * (a - b)).sum();
        10.0 * (sound / noise.max(1.0)).log10()
    }

    #[test]
    fn a_voice_stays_clear() {
        let mut encoder = Encoder::default();
        // Two tones at once, as in a vowel.
        let moments: Vec<Moment> = (0..25)
            .map(|at| super::super::mix(&Tone::moment(220, at, 0.2), &Tone::moment(730, at, 0.1)))
            .collect();
        let packets: Vec<_> = moments.iter().map(|moment| encoder.encode(moment)).collect();
        assert!(packets.iter().all(|packet| packet.len() == PACKET));
        let heard: Vec<Moment> = packets.iter().map(|packet| decode(packet).unwrap()).collect();
        let clear = clearness(&moments[1..], &heard[1..]);
        assert!(clear > 25.0, "{clear} dB");
        // Each can be read without those before it.
        assert_eq!(decode(&packets[20]).unwrap(), heard[20]);
    }

    #[test]
    fn silence_stays_silent() {
        let mut encoder = Encoder::default();
        encoder.encode(&Tone::moment(440, 0, 0.9));
        for _ in 0..5 {
            encoder.encode(&SILENCE);
        }
        let heard = decode(&encoder.encode(&SILENCE)).unwrap();
        assert!(heard.iter().all(|sample| sample.abs() <= 8), "{:?}", heard.iter().max());
    }

    #[test]
    fn what_is_not_a_packet_is_left_out() {
        assert!(decode(&[]).is_none());
        assert!(decode(&[0; PACKET - 1]).is_none());
        assert!(decode(&[0; PACKET + 1]).is_none());
        let mut packet = [0; PACKET];
        packet[2] = 89;
        assert!(decode(&packet).is_none());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        /// Whatever arrives from the network or a microphone, it is only sound.
        #[test]
        fn nothing_makes_it_panic(
            packet in prop::collection::vec(any::<u8>(), PACKET),
            samples in prop::collection::vec(any::<i16>(), SAMPLES),
        ) {
            let _ = decode(&packet);
            let moment: Moment = samples.try_into().unwrap();
            prop_assert!(decode(&Encoder::default().encode(&moment)).is_some());
        }
    }
}
