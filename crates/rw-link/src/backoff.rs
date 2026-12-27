use std::time::Duration;

const FIRST: Duration = Duration::from_secs(1);
const LONGEST: Duration = Duration::from_secs(30);

/// Spaces out reconnection attempts.
///
/// Each wait roughly doubles up to half a minute. The random part matters: when
/// a room's network comes back, thirty PCs shouldn't all connect at once.
#[derive(Debug, Default)]
pub struct Backoff {
    attempt: u32,
}

impl Backoff {
    pub fn reset(&mut self) {
        self.attempt = 0;
    }

    pub fn next_delay(&mut self) -> Duration {
        let mut byte = [128u8];
        // Without randomness the middle of the range is still a fine delay.
        let _ = getrandom::fill(&mut byte);
        self.delay_with(f64::from(byte[0]) / 255.0)
    }

    /// `random` runs from 0 to 1 and picks a point between 75% and 125%.
    fn delay_with(&mut self, random: f64) -> Duration {
        let base = FIRST.saturating_mul(1 << self.attempt.min(5)).min(LONGEST);
        self.attempt = self.attempt.saturating_add(1);
        base.mul_f64(0.75 + random.clamp(0.0, 1.0) / 2.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_grow_then_level_off_and_reset() {
        let mut backoff = Backoff::default();
        let waits: Vec<_> = (0..8).map(|_| backoff.delay_with(0.5).as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30, 30]);
        backoff.reset();
        assert_eq!(backoff.delay_with(0.5), FIRST);
    }

    #[test]
    fn randomness_stays_within_a_quarter_either_way() {
        assert_eq!(Backoff::default().delay_with(0.0), Duration::from_millis(750));
        assert_eq!(Backoff::default().delay_with(1.0), Duration::from_millis(1250));
        for _ in 0..200 {
            let wait = Backoff::default().next_delay();
            assert!((750..=1250).contains(&wait.as_millis()), "{wait:?}");
        }
    }

    #[test]
    fn never_overflows() {
        let mut backoff = Backoff { attempt: u32::MAX };
        assert!(backoff.delay_with(1.0) <= LONGEST.mul_f64(1.25));
    }
}
