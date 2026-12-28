//! Leaves room on the network for others.

use std::time::Duration;

use tokio::{
    sync::{Mutex, watch},
    time::{Instant, sleep_until},
};

/// Keeps everything together below a number of bytes per second.
pub(super) struct Throttle {
    limit: watch::Sender<Option<u64>>,
    /// When the next part may go. Whoever waits for it holds the lock, and the others
    /// stand in line behind it.
    free: Mutex<Instant>,
}

impl Throttle {
    pub(super) fn new(limit: Option<u64>) -> Self {
        Self { limit: watch::Sender::new(limit), free: Mutex::new(Instant::now()) }
    }

    pub(super) fn set(&self, limit: Option<u64>) {
        self.limit.send_replace(limit);
    }

    /// Waits until so many bytes may go.
    pub(super) async fn pass(&self, bytes: usize) {
        let mut limit = self.limit.subscribe();
        if limit.borrow().is_none() {
            return;
        }
        let mut free = self.free.lock().await;
        loop {
            let Some(speed) = *limit.borrow_and_update() else {
                *free = Instant::now();
                return;
            };
            let now = Instant::now();
            if *free <= now {
                *free = now + Duration::from_secs_f64(bytes as f64 / speed.max(1) as f64);
                return;
            }
            tokio::select! {
                () = sleep_until(*free) => {}
                // What was planned at the old speed doesn't count any more.
                _ = limit.changed() => *free = now,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    const PART: usize = 1000;

    #[tokio::test(start_paused = true)]
    async fn all_together_stay_below_the_limit() {
        let throttle = Arc::new(Throttle::new(Some(10_000)));
        let start = Instant::now();
        let send = |parts: usize| {
            let throttle = Arc::clone(&throttle);
            tokio::spawn(async move {
                for _ in 0..parts {
                    throttle.pass(PART).await;
                }
            })
        };
        let (one, two) = (send(10), send(10));
        one.await.unwrap();
        two.await.unwrap();
        // 20 parts of a tenth of a second each. Nobody waits after the last one.
        let took = start.elapsed().as_secs_f64();
        assert!((1.85..2.0).contains(&took), "{took}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_limit_counts_at_once() {
        let throttle = Arc::new(Throttle::new(Some(1)));
        throttle.pass(PART).await;
        // At this speed it would be a quarter of an hour.
        let waiting = Arc::clone(&throttle);
        let waiting = tokio::spawn(async move { waiting.pass(PART).await });
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!waiting.is_finished());
        let start = Instant::now();
        throttle.set(Some(1_000_000));
        waiting.await.unwrap();
        throttle.set(None);
        throttle.pass(usize::MAX).await;
        throttle.pass(usize::MAX).await;
        assert!(start.elapsed() < Duration::from_millis(5));
        // And what was sent without a limit isn't held against anyone later.
        throttle.set(Some(1000));
        throttle.pass(PART).await;
        assert!(start.elapsed() < Duration::from_millis(1100));
    }
}
