//! A microphone and loudspeakers that are only made up, for tests and the practice
//! class. Nobody is recorded and nothing makes a noise.

use std::{
    thread,
    time::{Duration, Instant},
};

use super::{LENGTH, Microphone, Moment, RATE, SAMPLES, SoundError, Speaker};

/// Keeps time the way a device does.
#[derive(Default)]
struct Pace(Option<Instant>);

impl Pace {
    fn wait(&mut self) {
        let now = Instant::now();
        let due = self.0.map_or(now, |last| last + LENGTH);
        thread::sleep(due.saturating_duration_since(now));
        // Whoever was away for long doesn't have to make up for it.
        self.0 = Some(due.max(now.checked_sub(Duration::from_millis(200)).unwrap_or(now)));
    }
}

/// A microphone that hears one steady tone.
pub struct Tone {
    hertz: u32,
    at: usize,
    pace: Pace,
}

impl Tone {
    pub fn new(hertz: u32) -> Self {
        Self { hertz, at: 0, pace: Pace::default() }
    }

    /// The part of a tone that is heard in moment number `at`. The loudest there is has
    /// a volume of 1.
    pub fn moment(hertz: u32, at: usize, volume: f64) -> Moment {
        let turn = f64::from(hertz) * std::f64::consts::TAU / f64::from(RATE);
        std::array::from_fn(|sample| {
            let angle = (at * SAMPLES + sample) as f64 * turn;
            (angle.sin() * volume * f64::from(i16::MAX)) as i16
        })
    }
}

impl Microphone for Tone {
    fn listen(&mut self) -> Result<Moment, SoundError> {
        self.pace.wait();
        self.at += 1;
        Ok(Self::moment(self.hertz, self.at - 1, 0.25))
    }
}

/// A microphone that hears whatever somebody makes up, moment by moment.
pub struct Singer<F> {
    sing: F,
    pace: Pace,
}

impl<F: FnMut() -> Moment> Singer<F> {
    pub fn new(sing: F) -> Self {
        Self { sing, pace: Pace::default() }
    }
}

impl<F: FnMut() -> Moment> Microphone for Singer<F> {
    fn listen(&mut self) -> Result<Moment, SoundError> {
        self.pace.wait();
        Ok((self.sing)())
    }
}

/// Loudspeakers that hand what they play to somebody else.
pub struct Listener<V, F> {
    volume: V,
    hear: F,
    pace: Pace,
}

impl<V: FnMut() -> u8, F: FnMut(&Moment)> Listener<V, F> {
    pub fn new(volume: V, hear: F) -> Self {
        Self { volume, hear, pace: Pace::default() }
    }
}

impl<V: FnMut() -> u8, F: FnMut(&Moment)> Speaker for Listener<V, F> {
    fn play(&mut self, moment: &Moment) -> Result<(), SoundError> {
        self.pace.wait();
        (self.hear)(moment);
        Ok(())
    }

    fn volume(&mut self) -> Result<u8, SoundError> {
        Ok((self.volume)())
    }
}

/// How high a single tone is, in hertz, or `None` if it is as good as silent.
pub fn pitch(moment: &Moment) -> Option<u32> {
    if moment.iter().all(|sample| sample.abs() < 200) {
        return None;
    }
    let mut rises = (1..SAMPLES).filter(|at| moment[at - 1] < 0 && moment[*at] >= 0);
    let (first, last) = (rises.next()?, rises.next_back()?);
    let turns = (first + 1..=last).filter(|at| moment[at - 1] < 0 && moment[*at] >= 0).count();
    Some((turns * RATE as usize / (last - first)) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tones_are_told_apart() {
        for hertz in [220, 440, 1000] {
            let heard = pitch(&Tone::moment(hertz, 7, 0.3)).unwrap();
            assert!(heard.abs_diff(hertz) * 20 < hertz, "{heard} instead of {hertz}");
        }
        assert_eq!(pitch(&[0; SAMPLES]), None);
    }
}
