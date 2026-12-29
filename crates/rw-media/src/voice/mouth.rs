//! Turns what somebody says into packets.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use super::{Encoder, Microphone, Moment, Open, RETRY};

/// A microphone that is listened to. Dropping this closes it.
pub struct Mouth {
    is_muted: Arc<AtomicBool>,
    has_ended: Arc<AtomicBool>,
}

impl Mouth {
    /// `said` gets every moment and its packet, unless this is muted. `report` hears why
    /// the microphone doesn't work, and `None` once it does.
    pub fn start(
        open: Open<dyn Microphone>,
        report: impl FnMut(Option<String>) + Send + 'static,
        said: impl FnMut(&Moment, Vec<u8>) + Send + 'static,
    ) -> io::Result<Self> {
        let (is_muted, has_ended) = (Arc::default(), Arc::default());
        let mouth = Self { is_muted: Arc::clone(&is_muted), has_ended: Arc::clone(&has_ended) };
        thread::Builder::new()
            .name("rw-mouth".into())
            .spawn(move || listen(&open, (&is_muted, &has_ended), report, said))?;
        Ok(mouth)
    }

    pub fn mute(&self, muted: bool) {
        self.is_muted.store(muted, Ordering::Relaxed);
    }

    pub fn is_muted(&self) -> bool {
        self.is_muted.load(Ordering::Relaxed)
    }
}

impl Drop for Mouth {
    fn drop(&mut self) {
        self.has_ended.store(true, Ordering::Relaxed);
    }
}

fn listen(
    open: &Open<dyn Microphone>,
    (is_muted, has_ended): (&AtomicBool, &AtomicBool),
    mut report: impl FnMut(Option<String>),
    mut said: impl FnMut(&Moment, Vec<u8>),
) {
    let mut encoder = Encoder::default();
    let mut problem = None;
    let mut is_new = true;
    let mut say = |now: Option<String>| {
        if std::mem::take(&mut is_new) || problem != now {
            problem.clone_from(&now);
            report(now);
        }
    };
    let mut microphone: Option<Box<dyn Microphone>> = None;
    while !has_ended.load(Ordering::Relaxed) {
        let heard = match &mut microphone {
            Some(open) => open.listen(),
            None => match open() {
                Ok(opened) => {
                    microphone = Some(opened);
                    continue;
                }
                Err(error) => {
                    say(Some(error.to_string()));
                    thread::sleep(RETRY);
                    continue;
                }
            },
        };
        match heard {
            // Nobody wants to hear what is said after the end.
            Ok(_) if has_ended.load(Ordering::Relaxed) => return,
            Ok(moment) => {
                say(None);
                if !is_muted.load(Ordering::Relaxed) {
                    let packet = encoder.encode(&moment);
                    said(&moment, packet);
                }
            }
            Err(error) => {
                tracing::info!(%error, "the microphone has stopped");
                microphone = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::mpsc::{self, RecvTimeoutError},
        time::Duration,
    };

    use super::{
        super::{SoundError, Tone, decode, pitch},
        *,
    };

    const LIMIT: Duration = Duration::from_secs(5);

    #[test]
    fn a_muted_microphone_sends_nothing() {
        let (says, packets) = mpsc::channel();
        let open: Open<dyn Microphone> = Arc::new(|| Ok(Box::new(Tone::new(500))));
        let mouth = Mouth::start(open, |_| {}, move |_, packet| drop(says.send(packet))).unwrap();
        let heard = decode(&packets.recv_timeout(LIMIT).unwrap()).unwrap();
        assert!((480..520).contains(&pitch(&heard).unwrap()));

        mouth.mute(true);
        // What was on its way when it was muted.
        while packets.recv_timeout(Duration::from_millis(150)).is_ok() {}
        assert!(mouth.is_muted());
        mouth.mute(false);
        packets.recv_timeout(LIMIT).unwrap();
        drop(mouth);
        while packets.recv_timeout(LIMIT).is_ok() {}
        assert_eq!(packets.recv_timeout(LIMIT), Err(RecvTimeoutError::Disconnected));
    }

    #[test]
    fn a_missing_microphone_is_reported_once() {
        let (says, reports) = mpsc::channel();
        let open: Open<dyn Microphone> = Arc::new(|| Err(SoundError::NoMicrophone));
        let _mouth = Mouth::start(open, move |report| drop(says.send(report)), |_, _| {}).unwrap();
        let reason = SoundError::NoMicrophone.to_string();
        assert_eq!(reports.recv_timeout(LIMIT), Ok(Some(reason)));
        assert!(reports.recv_timeout(Duration::from_millis(1300)).is_err());
    }
}
