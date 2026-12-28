//! A made-up PC, as the desk sees it.

use std::{
    collections::HashMap,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use rw_media::{CaptureError, Grab, ScreenSource};
use rw_proto::{
    InputEvent, KeyStep, MediaPacket, MonitorChoice, MonitorInfo, ScreenState, StudentStatus,
};
use rw_student::{AskAgain, Platform, Scene};

use super::{
    screens::{Facts, Job, SIZE, Screens, lock},
    share::ClassShare,
};

/// Drawing never takes this long. The thread has ended, then.
const PATIENCE: Duration = Duration::from_secs(5);

pub struct PracticePc {
    seat: usize,
    jobs: mpsc::Sender<Job>,
    facts: Arc<Facts>,
    share: Arc<ClassShare>,
}

impl PracticePc {
    pub fn new(screens: &Screens, seat: usize) -> Self {
        let facts = Arc::clone(&screens.facts[seat]);
        {
            let mut status = lock(&facts.status);
            status.user = Some(format!("student{}", seat + 1));
            status.monitors = vec![monitor()];
        }
        Self { seat, jobs: screens.jobs.clone(), facts, share: Arc::clone(&screens.share) }
    }

    fn send(&self, job: Job) {
        // Nobody listens any more while the class is leaving.
        let _ = self.jobs.send(job);
    }
}

fn monitor() -> MonitorInfo {
    MonitorInfo {
        name: "Made-up monitor".into(),
        left: 0,
        top: 0,
        width: SIZE.0,
        height: SIZE.1,
        primary: true,
    }
}

impl Platform for PracticePc {
    fn open_screen(&self) -> Result<Box<dyn ScreenSource>, CaptureError> {
        Ok(Box::new(MadeUpPictures {
            seat: self.seat,
            jobs: self.jobs.clone(),
            seen: HashMap::new(),
        }))
    }

    fn status(&self) -> StudentStatus {
        lock(&self.facts.status).clone()
    }

    fn show(&self, scene: &Scene) {
        self.send(Job::Show(self.seat, Box::new(scene.clone())));
    }

    fn show_shared(&self, packet: MediaPacket, again: &AskAgain) {
        self.share.play(packet, again, &self.jobs);
    }

    fn lock_input(&self, _locked: bool) -> Result<(), String> {
        Ok(())
    }

    fn input(&self, event: InputEvent, _monitor: MonitorChoice) {
        self.send(Job::Input(self.seat, event));
    }

    fn press_keys(&self, steps: &[KeyStep]) -> Result<(), String> {
        for step in steps {
            match step {
                KeyStep::Press { modifiers, key } => {
                    self.send(Job::Press(self.seat, *modifiers, *key));
                }
                KeyStep::Text(text) => {
                    for letter in text.chars() {
                        self.send(Job::Input(self.seat, InputEvent::Text(letter)));
                    }
                }
                KeyStep::Pause { milliseconds } => {
                    thread::sleep(Duration::from_millis(u64::from(*milliseconds)));
                }
            }
        }
        Ok(())
    }

    fn clipboard(&self) -> Result<String, String> {
        Ok(lock(&self.facts.copied).clone())
    }

    fn set_clipboard(&self, text: &str) -> Result<(), String> {
        text.clone_into(&mut lock(&self.facts.copied));
        Ok(())
    }
}

struct MadeUpPictures {
    seat: usize,
    jobs: mpsc::Sender<Job>,
    /// The number of the last picture for each choice.
    seen: HashMap<MonitorChoice, u64>,
}

impl ScreenSource for MadeUpPictures {
    fn monitors(&mut self) -> Result<Vec<MonitorInfo>, CaptureError> {
        Ok(vec![monitor()])
    }

    fn next_frame(
        &mut self,
        choice: MonitorChoice,
        timeout: Duration,
    ) -> Result<Grab, CaptureError> {
        if let MonitorChoice::Index(index @ 1..) = choice {
            return Err(CaptureError::NoSuchMonitor(index));
        }
        let (reply, answer) = mpsc::sync_channel(1);
        let seen = self.seen.get(&choice).copied().unwrap_or(0);
        let job = Job::Picture { seat: self.seat, seen, reply };
        let answer = self.jobs.send(job).ok().and_then(|()| answer.recv_timeout(PATIENCE).ok());
        match answer {
            Some(Some((number, frame))) => {
                self.seen.insert(choice, number);
                Ok(Grab::Frame(frame))
            }
            Some(None) => {
                thread::sleep(timeout);
                Ok(Grab::Unchanged)
            }
            None => {
                thread::sleep(timeout);
                Ok(Grab::Blocked(ScreenState::Unavailable))
            }
        }
    }
}
