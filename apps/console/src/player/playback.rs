//! Where somebody is in a recording, without any window or file.

use std::time::Duration;

/// While still times are skipped, nothing stands still for longer than this.
const STILL: f64 = 1000.0;
/// How long the timer may have been late before the recording waits for it.
const MOST_LATE: Duration = Duration::from_millis(500);

/// All times are in milliseconds since the recording began.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playback {
    times: Vec<u64>,
    length: u64,
    at: f64,
    pub is_playing: bool,
    pub speed: f64,
    pub skips_still: bool,
}

impl Playback {
    pub fn new(times: Vec<u64>, length: u64) -> Self {
        let length = length.max(times.last().copied().unwrap_or(0));
        Self { times, length, at: 0.0, is_playing: false, speed: 1.0, skips_still: true }
    }

    pub fn at(&self) -> u64 {
        self.at as u64
    }

    pub fn length(&self) -> u64 {
        self.length
    }

    /// The picture that is on the screen at this point.
    pub fn index(&self) -> usize {
        self.times.partition_point(|time| *time as f64 <= self.at).saturating_sub(1)
    }

    pub fn go_to(&mut self, at: f64) {
        self.at = at.clamp(0.0, self.length as f64);
    }

    pub fn jump(&mut self, milliseconds: f64) {
        self.go_to(self.at + milliseconds);
    }

    /// To the next picture or the one before, and stays there.
    pub fn step(&mut self, forward: bool) {
        self.is_playing = false;
        let index = self.index();
        let next = if forward { index + 1 } else { index.saturating_sub(1) };
        if let Some(time) = self.times.get(next) {
            self.at = *time as f64;
        }
    }

    /// At the end, it begins again.
    pub fn toggle(&mut self) {
        self.is_playing = !self.is_playing && !self.times.is_empty();
        if self.is_playing && self.at >= self.length as f64 {
            self.at = 0.0;
        }
    }

    /// Goes on by as much time as has passed in front of the screen.
    pub fn advance(&mut self, passed: Duration) {
        if !self.is_playing {
            return;
        }
        let mut left = passed.min(MOST_LATE).as_secs_f64() * 1000.0;
        while self.skips_still && left > 0.0 {
            // A still time only takes as long as this in front of the screen.
            let index = self.index();
            let since = self.times.get(index).copied().unwrap_or(0) as f64;
            let next = self.times.get(index + 1).copied().unwrap_or(self.length) as f64;
            let skip_from = (since + STILL * self.speed).max(self.at);
            if skip_from >= next || self.at + left * self.speed < skip_from {
                break;
            }
            left -= (skip_from - self.at) / self.speed;
            self.at = next;
            if index + 1 >= self.times.len() {
                break;
            }
        }
        self.go_to(self.at + left.max(0.0) * self.speed);
        if self.at >= self.length as f64 {
            self.is_playing = false;
        }
    }

    /// How much happened in each part of the recording, from 0 to 1.
    pub fn activity(&self, parts: usize) -> Vec<f32> {
        let mut counts = vec![0_u32; parts];
        for time in &self.times {
            let part = (*time as u128 * parts as u128 / u128::from(self.length.max(1))) as usize;
            if let Some(count) = counts.get_mut(part.min(parts.saturating_sub(1))) {
                *count += 1;
            }
        }
        let most = counts.iter().copied().max().unwrap_or(0).max(1);
        counts.into_iter().map(|count| (count as f32 / most as f32).sqrt()).collect()
    }
}

/// "4:05" or "1:04:05".
pub fn time_text(milliseconds: u64) -> String {
    let seconds = milliseconds / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK: Duration = Duration::from_millis(100);

    fn playing(times: &[u64], length: u64) -> Playback {
        let mut playback = Playback::new(times.to_vec(), length);
        playback.toggle();
        playback
    }

    #[test]
    fn it_plays_to_the_end_and_begins_again() {
        let mut playback = playing(&[0, 400, 800], 1000);
        let mut seen = vec![playback.index()];
        while playback.is_playing {
            playback.advance(TICK);
            seen.push(playback.index());
        }
        assert_eq!(seen, [0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2]);
        assert_eq!(playback.at(), 1000);
        playback.toggle();
        assert_eq!((playback.at(), playback.is_playing), (0, true));
    }

    #[test]
    fn faster_means_that_more_time_passes() {
        let mut playback = playing(&[0, 500, 1000, 1500], 10_000);
        playback.speed = 8.0;
        playback.advance(TICK);
        assert_eq!(playback.at(), 800);
        // A timer that was very late doesn't make it jump far.
        playback.speed = 1.0;
        playback.go_to(0.0);
        playback.advance(Duration::from_secs(20));
        assert_eq!(playback.at(), 500);
    }

    #[test]
    fn still_times_are_cut_short() {
        let mut playback = playing(&[0, 60_000, 60_500], 600_000);
        for _ in 0..10 {
            playback.advance(TICK);
        }
        assert_eq!(playback.at(), 60_000, "one second is enough");
        for _ in 0..15 {
            playback.advance(TICK);
        }
        assert!(!playback.is_playing, "and after the last picture too: {playback:?}");
        assert_eq!(playback.at(), 600_000);

        let mut whole = playing(&[0, 60_000], 61_000);
        whole.skips_still = false;
        for _ in 0..20 {
            whole.advance(TICK);
        }
        assert_eq!(whole.at(), 2000);
    }

    #[test]
    fn steps_go_from_picture_to_picture() {
        let mut playback = playing(&[0, 700, 900], 5000);
        playback.step(true);
        assert_eq!((playback.at(), playback.is_playing), (700, false));
        playback.step(true);
        playback.step(true);
        assert_eq!(playback.at(), 900, "there are no more");
        playback.go_to(800.0);
        playback.step(false);
        assert_eq!(playback.at(), 0);
        playback.jump(-10_000.0);
        assert_eq!(playback.at(), 0);
        playback.jump(1e9);
        assert_eq!((playback.at(), playback.index()), (5000, 2));
    }

    #[test]
    fn an_empty_recording_does_no_harm() {
        let mut playback = playing(&[], 0);
        assert!(!playback.is_playing);
        playback.advance(TICK);
        playback.step(true);
        assert_eq!((playback.index(), playback.at()), (0, 0));
        assert_eq!(playback.activity(3), [0.0; 3]);
    }

    #[test]
    fn the_timeline_shows_where_something_happened() {
        let playback = Playback::new(vec![0, 10, 20, 30, 950], 1000);
        assert_eq!(playback.activity(4), [1.0, 0.0, 0.0, 0.5]);
        assert_eq!([4_000, 65_000, 3_845_000].map(time_text), ["0:04", "1:05", "1:04:05"]);
    }
}
