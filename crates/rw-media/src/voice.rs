//! Voices, from a microphone here to loudspeakers somewhere else.
//!
//! A [`Mouth`] listens to a [`Microphone`] and turns it into packets, and an [`Ear`]
//! turns packets into sound for a [`Speaker`]. Each has a thread of its own, goes on
//! trying while its device doesn't work, and ends when it is dropped.

mod adpcm;
mod devices;
mod ear;
mod made_up;
mod mouth;

pub use adpcm::{Encoder, PACKET, decode};
pub use devices::{DefaultMicrophone, DefaultSpeaker};
pub use ear::Ear;
pub use made_up::{Listener, Singer, Tone, pitch};
pub use mouth::Mouth;

use std::time::Duration;

/// Samples a second. It carries everything that matters in speech.
pub const RATE: u32 = 16_000;
/// Samples in a [`Moment`].
pub const SAMPLES: usize = 640;
/// How long a [`Moment`] lasts.
pub const LENGTH: Duration = Duration::from_millis(SAMPLES as u64 * 1000 / RATE as u64);

/// What fits into one packet.
pub type Moment = [i16; SAMPLES];
pub const SILENCE: Moment = [0; SAMPLES];

/// How long to wait before trying a device again.
const RETRY: Duration = Duration::from_secs(1);
/// How often to look whether the device is still the right one.
const LOOK: Duration = Duration::from_secs(1);

/// Every message is a sentence about this PC.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SoundError {
    #[error("there are no speakers or headphones here")]
    NoSpeaker,
    #[error("there is no microphone here")]
    NoMicrophone,
    #[error("Windows doesn't let programs use the microphone here")]
    NotAllowed,
    #[error("the sound is being switched to another device")]
    Moved,
    #[error("the sound doesn't work here: {0}")]
    Windows(windows::core::Error),
}

/// Something to speak into.
pub trait Microphone {
    /// Waits for the next moment. One follows the other without a gap.
    fn listen(&mut self) -> Result<Moment, SoundError>;
}

/// Something to be heard from.
pub trait Speaker {
    /// Returns once there is room for the next moment, which sets the pace for whoever
    /// calls this.
    fn play(&mut self, moment: &Moment) -> Result<(), SoundError>;

    /// How loud it is, in percent and 0 while it is switched off.
    fn volume(&mut self) -> Result<u8, SoundError>;
}

/// Opens a device. It is called on the thread that uses it, again after every failure.
pub type Open<T> = std::sync::Arc<dyn Fn() -> Result<Box<T>, SoundError> + Send + Sync>;

/// How loud somebody speaks, from 0 to 100 as people hear it.
pub fn level(moment: &Moment) -> u8 {
    const QUIET: f64 = -55.0;
    const LOUD: f64 = -10.0;
    let sum: f64 = moment.iter().map(|sample| f64::from(*sample).powi(2)).sum();
    let share = (sum / SAMPLES as f64).sqrt() / f64::from(i16::MAX);
    if share <= 0.0 {
        return 0;
    }
    (((20.0 * share.log10() - QUIET) / (LOUD - QUIET)).clamp(0.0, 1.0) * 100.0).round() as u8
}

/// Two voices at once.
pub fn mix(one: &Moment, other: &Moment) -> Moment {
    std::array::from_fn(|at| one[at].saturating_add(other[at]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_level_goes_from_silence_to_shouting() {
        assert_eq!(level(&SILENCE), 0);
        assert_eq!(level(&[i16::MAX; SAMPLES]), 100);
        let quiet = level(&Tone::moment(300, 0, 0.02));
        let loud = level(&Tone::moment(300, 0, 0.2));
        assert!((20..60).contains(&quiet) && (70..100).contains(&loud), "{quiet} and {loud}");
    }

    #[test]
    fn two_loud_voices_do_not_turn_into_noise() {
        assert_eq!(mix(&[30_000; SAMPLES], &[30_000; SAMPLES]), [i16::MAX; SAMPLES]);
        assert_eq!(mix(&[100; SAMPLES], &[-40; SAMPLES]), [60; SAMPLES]);
    }
}
