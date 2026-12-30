//! Seeing students through their own cameras.
//!
//! The teacher can only ask. Pictures come once a student has switched the camera on,
//! and every new connection or sign-in begins without them.

use std::{collections::HashMap, sync::Arc, time::Duration};

use jiff::Timestamp;
use rw_proto::{
    CameraCommand, CameraEvent, CameraId, CameraOff, CameraOptions, Command, PublicKey, StreamId,
};

use crate::{
    ConsoleEvent, ConsoleHandle, RequestError,
    console::{Shared, lock},
};

/// What the pictures of a student's camera are marked with.
pub const CAMERA: StreamId = StreamId(998);
/// How long a student has to say yes.
const PATIENCE: Duration = Duration::from_secs(45);

/// How far a request has got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CameraStage {
    /// The student hasn't said yet.
    Asked,
    On {
        since: Timestamp,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraState {
    pub stage: CameraStage,
    /// Why there are no pictures although the camera is on.
    pub trouble: Option<String>,
}

/// Why a camera is off again, or never went on, without the teacher wanting it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CameraEnd {
    /// The student didn't want to be seen.
    Declined,
    NoAnswer,
    SwitchedOff,
    /// The student's keyboard and mouse were locked or in use by a teacher, so the student
    /// couldn't have decided by themselves.
    NotFree,
    SignedOut,
    /// The connection to the PC was lost.
    Lost,
    /// The PC couldn't ask the student.
    Refused(String),
}

/// A student's camera, as the core keeps it.
pub(crate) struct Lens {
    id: CameraId,
    /// The connection that the student was asked over.
    connection: u64,
    state: CameraState,
}

/// How the pictures should be if this many come at once.
fn options(id: CameraId, count: usize) -> CameraOptions {
    let (interval_ms, max_width, max_height) = match count {
        0..=1 => (125, 640, 480),
        2..=6 => (250, 480, 360),
        7..=12 => (500, 320, 240),
        _ => (1000, 320, 240),
    };
    CameraOptions { id, stream: CAMERA, interval_ms, max_width, max_height, quality: 70 }
}

impl Shared {
    fn ask_to_be_seen(self: &Arc<Self>, pc: PublicKey, options: CameraOptions) {
        let Some(session) = self.sessions().get(&pc).cloned() else { return };
        let camera = options.id;
        let state = CameraState { stage: CameraStage::Asked, trouble: None };
        let lens = Lens { id: camera, connection: session.id(), state };
        lock(&self.cameras).insert(pc, lens);
        let submitted = session.submit(&Command::Camera(CameraCommand::Ask(options)));
        let shared = Arc::clone(self);
        self.runtime.spawn(async move {
            match session.finish(&shared, submitted).await {
                Ok(_) => {}
                Err(RequestError::Offline) => {
                    return shared.end_camera(&pc, camera, CameraEnd::Lost);
                }
                Err(error) => {
                    let why = CameraEnd::Refused(error.to_string());
                    return shared.end_camera(&pc, camera, why);
                }
            }
            let shared = {
                let weak = Arc::downgrade(&shared);
                drop(shared);
                tokio::time::sleep(PATIENCE).await;
                weak.upgrade()
            };
            let Some(shared) = shared else { return };
            let still_waits =
                shared.with_lens(&pc, camera, |lens| lens.state.stage == CameraStage::Asked);
            if still_waits == Some(true) {
                shared.send(&pc, &Command::Camera(CameraCommand::End(camera)));
                shared.end_camera(&pc, camera, CameraEnd::NoAnswer);
            }
        });
    }

    /// `None` if this isn't about the camera that the teacher waits for or sees now.
    fn with_lens<T>(
        &self,
        pc: &PublicKey,
        camera: CameraId,
        then: impl FnOnce(&mut Lens) -> T,
    ) -> Option<T> {
        lock(&self.cameras).get_mut(pc).filter(|lens| lens.id == camera).map(then)
    }

    /// Whether these pictures are from a camera that the student has switched on.
    pub(crate) fn may_see(&self, pc: &PublicKey, connection: u64) -> bool {
        lock(&self.cameras).get(pc).is_some_and(|lens| {
            lens.connection == connection && matches!(lens.state.stage, CameraStage::On { .. })
        })
    }

    /// It is over, and not because the teacher wanted it.
    fn end_camera(&self, pc: &PublicKey, camera: CameraId, why: CameraEnd) {
        let ended = {
            let mut cameras = lock(&self.cameras);
            let is_it = cameras.get(pc).is_some_and(|lens| lens.id == camera);
            is_it.then(|| cameras.remove(pc))
        };
        if ended.is_none() {
            return;
        }
        let word = match &why {
            CameraEnd::Declined => Some("camera.declined"),
            CameraEnd::NoAnswer => Some("camera.no-answer"),
            CameraEnd::SwitchedOff => Some("camera.switched-off"),
            // These are in the log already, or nobody's doing.
            CameraEnd::NotFree | CameraEnd::SignedOut | CameraEnd::Lost | CameraEnd::Refused(_) => {
                None
            }
        };
        if let Some(word) = word {
            self.note_student(pc, word);
        }
        self.emit(ConsoleEvent::CameraEnded { pc: *pc, why });
        self.emit(ConsoleEvent::CamerasChanged);
    }

    pub(crate) fn heard_about_camera(&self, pc: &PublicKey, event: CameraEvent) {
        match event {
            CameraEvent::On(camera) => {
                let is_new = self.with_lens(pc, camera, |lens| {
                    let was_waiting = lens.state.stage == CameraStage::Asked;
                    if was_waiting {
                        lens.state.stage = CameraStage::On { since: Timestamp::now() };
                    }
                    was_waiting
                });
                if is_new != Some(true) {
                    return;
                }
                self.note_student(pc, "camera.accepted");
            }
            CameraEvent::Ended { camera, why } => {
                let was_waiting =
                    self.with_lens(pc, camera, |lens| lens.state.stage == CameraStage::Asked);
                let Some(was_waiting) = was_waiting else { return };
                let why = match why {
                    CameraOff::ByStudent if was_waiting => CameraEnd::Declined,
                    CameraOff::ByStudent => CameraEnd::SwitchedOff,
                    CameraOff::NotFree => CameraEnd::NotFree,
                    CameraOff::SignedOut => CameraEnd::SignedOut,
                    CameraOff::Broken(reason) => CameraEnd::Refused(reason),
                };
                return self.end_camera(pc, camera, why);
            }
            CameraEvent::Trouble { camera, reason } => {
                if self.with_lens(pc, camera, |lens| lens.state.trouble = reason).is_none() {
                    return;
                }
            }
        }
        self.emit(ConsoleEvent::CamerasChanged);
    }

    /// A connection has ended, and whoever is back has to be asked again.
    pub(crate) fn left_camera(&self, pc: &PublicKey, connection: u64) {
        let lost = {
            let cameras = lock(&self.cameras);
            cameras.get(pc).filter(|lens| lens.connection == connection).map(|lens| lens.id)
        };
        if let Some(camera) = lost {
            self.end_camera(pc, camera, CameraEnd::Lost);
        }
    }
}

impl ConsoleHandle {
    /// Asks these students to switch their camera on. Those who are away, or who have
    /// been asked already, are left alone.
    pub fn ask_for_cameras(&self, pcs: &[PublicKey]) {
        let shared = &self.shared;
        if shared.is_closing() {
            return;
        }
        let known: Vec<PublicKey> = lock(&shared.cameras).keys().copied().collect();
        let online: Vec<PublicKey> = {
            let sessions = shared.sessions();
            let online = pcs.iter().filter(|pc| sessions.contains_key(pc) && !known.contains(pc));
            online.copied().collect()
        };
        let count = known.len() + online.len();
        for pc in online {
            shared.ask_to_be_seen(pc, options(shared.next_camera(), count));
        }
        shared.emit(ConsoleEvent::CamerasChanged);
    }

    /// No longer wants to see these students.
    pub fn stop_cameras(&self, pcs: &[PublicKey]) {
        for pc in pcs {
            let lens = lock(&self.shared.cameras).remove(pc);
            if let Some(lens) = lens {
                self.shared.send(pc, &Command::Camera(CameraCommand::End(lens.id)));
            }
        }
        self.shared.emit(ConsoleEvent::CamerasChanged);
    }

    /// Every student who is seen or has been asked, and how that is going.
    pub fn cameras(&self) -> HashMap<PublicKey, CameraState> {
        lock(&self.shared.cameras).iter().map(|(pc, lens)| (*pc, lens.state.clone())).collect()
    }
}
