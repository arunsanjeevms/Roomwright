//! Lets a voice be heard.

use std::{
    collections::VecDeque,
    io,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Instant,
};

use super::{LENGTH, LOOK, Moment, Open, RETRY, SILENCE, Speaker, decode};

/// What has to be there before the first word is played. Without it, every small delay
/// on the network could be heard.
const AHEAD: usize = 3;
/// More than this comes after a hold-up. What is oldest is then left out, or the voice
/// would stay behind for good.
const MOST: usize = 10;

/// Moments on their way to the loudspeakers.
struct Queue {
    waiting: VecDeque<Moment>,
    is_filling: bool,
}

impl Queue {
    fn new() -> Self {
        Self { waiting: VecDeque::with_capacity(MOST + 1), is_filling: true }
    }

    fn put(&mut self, moment: Moment) {
        self.waiting.push_back(moment);
        if self.waiting.len() > MOST {
            self.waiting.drain(..MOST + 1 - AHEAD);
        }
    }

    /// The next moment, or `None` for silence.
    fn take(&mut self) -> Option<Moment> {
        if self.is_filling && self.waiting.len() < AHEAD {
            return None;
        }
        let next = self.waiting.pop_front();
        self.is_filling = next.is_none();
        next
    }
}

pub struct Ear {
    queue: Arc<Mutex<Queue>>,
    has_ended: Arc<AtomicBool>,
}

impl Ear {
    /// `report` hears how loud it is in percent whenever that changes, or why there is no
    /// sound. `played` gets every moment as it is played, silent ones too, so it is
    /// called at a steady pace.
    pub fn start(
        open: Open<dyn Speaker>,
        report: impl FnMut(Result<u8, String>) + Send + 'static,
        played: impl FnMut(&Moment) + Send + 'static,
    ) -> io::Result<Self> {
        let queue = Arc::new(Mutex::new(Queue::new()));
        let has_ended = Arc::new(AtomicBool::new(false));
        let ear = Self { queue: Arc::clone(&queue), has_ended: Arc::clone(&has_ended) };
        thread::Builder::new()
            .name("rw-ear".into())
            .spawn(move || play(&open, (&queue, &has_ended), report, played))?;
        Ok(ear)
    }

    /// Takes the next packet. It never waits.
    pub fn hear(&self, packet: &[u8]) {
        match decode(packet) {
            Some(moment) => lock(&self.queue).put(moment),
            None => tracing::warn!("a moment of a voice could not be read"),
        }
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        self.has_ended.store(true, Ordering::Relaxed);
    }
}

fn lock(queue: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

fn play(
    open: &Open<dyn Speaker>,
    (queue, has_ended): (&Mutex<Queue>, &AtomicBool),
    mut report: impl FnMut(Result<u8, String>),
    mut played: impl FnMut(&Moment),
) {
    let mut said = None;
    let mut say = |now: Result<u8, String>| {
        if said.as_ref() != Some(&now) {
            said = Some(now.clone());
            report(now);
        }
    };
    let mut speaker: Option<Box<dyn Speaker>> = None;
    let mut looked: Option<Instant> = None;
    while !has_ended.load(Ordering::Relaxed) {
        if speaker.is_none() && looked.is_none_or(|looked| looked.elapsed() >= RETRY) {
            match open() {
                // The first look at it follows right away.
                Ok(opened) => (speaker, looked) = (Some(opened), None),
                Err(error) => {
                    looked = Some(Instant::now());
                    say(Err(error.to_string()));
                }
            }
            continue;
        }
        let moment = lock(queue).take().unwrap_or(SILENCE);
        played(&moment);
        let Some(open) = &mut speaker else {
            thread::sleep(LENGTH);
            continue;
        };
        let mut result = open.play(&moment);
        if result.is_ok() && looked.is_none_or(|looked| looked.elapsed() >= LOOK) {
            looked = Some(Instant::now());
            result = open.volume().map(|volume| say(Ok(volume)));
        }
        if let Err(error) = result {
            tracing::info!(%error, "a voice can't be heard for a moment");
            // One try right away: often there is another device already.
            (speaker, looked) = (None, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, time::Duration};

    use super::{
        super::{Encoder, Listener, SoundError, Tone, pitch},
        *,
    };

    #[test]
    fn a_voice_waits_for_a_few_moments_and_then_keeps_going() {
        let mut queue = Queue::new();
        let moment = |number| [number; super::super::SAMPLES];
        queue.put(moment(1));
        queue.put(moment(2));
        assert!(queue.take().is_none());
        queue.put(moment(3));
        for number in 1..=3 {
            assert_eq!(queue.take(), Some(moment(number)));
        }
        // It ran dry, so it waits again instead of stuttering.
        assert!(queue.take().is_none());
        queue.put(moment(4));
        assert!(queue.take().is_none());
    }

    #[test]
    fn a_voice_does_not_stay_behind_after_a_hold_up() {
        let mut queue = Queue::new();
        for number in 0..40 {
            queue.put([number; super::super::SAMPLES]);
        }
        assert!(queue.waiting.len() <= MOST);
        let newest = queue.waiting.back().map(|moment| moment[0]);
        assert_eq!(newest, Some(39));
    }

    #[test]
    fn what_is_said_is_heard() {
        let (heard, moments) = mpsc::channel();
        let open: Open<dyn Speaker> = {
            Arc::new(move || {
                let heard = heard.clone();
                Ok(Box::new(Listener::new(
                    || 60,
                    move |moment| {
                        let _ = heard.send(*moment);
                    },
                )))
            })
        };
        let (says, reports) = mpsc::channel();
        let ear = Ear::start(open, move |report| drop(says.send(report)), |_| {}).unwrap();
        let mut encoder = Encoder::default();
        for at in 0..8 {
            ear.hear(&encoder.encode(&Tone::moment(440, at, 0.3)));
        }
        let limit = Duration::from_secs(5);
        assert_eq!(reports.recv_timeout(limit), Ok(Ok(60)));
        let first = std::iter::from_fn(|| moments.recv_timeout(limit).ok())
            .find(|moment| *moment != SILENCE);
        let next = moments.recv_timeout(limit).unwrap();
        assert!(first.is_some() && (420..460).contains(&pitch(&next).unwrap()));
        drop(ear);
        // Its thread lets go of the loudspeakers.
        while moments.recv_timeout(limit).is_ok() {}
    }

    #[test]
    fn it_goes_on_once_there_are_loudspeakers() {
        let mut failures = 1;
        let failures = Mutex::new(move || {
            failures -= 1;
            failures >= 0
        });
        let open: Open<dyn Speaker> = Arc::new(move || match failures.lock().unwrap()() {
            true => Err(SoundError::NoSpeaker),
            false => Ok(Box::new(Listener::new(|| 0, |_| {}))),
        });
        let (says, reports) = mpsc::channel();
        let _ear = Ear::start(open, move |report| drop(says.send(report)), |_| {}).unwrap();
        let limit = Duration::from_secs(5);
        assert_eq!(reports.recv_timeout(limit), Ok(Err(SoundError::NoSpeaker.to_string())));
        assert_eq!(reports.recv_timeout(limit), Ok(Ok(0)), "it is there, but switched off");
    }
}
