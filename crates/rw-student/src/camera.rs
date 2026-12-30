//! The student's camera, for a teacher who has asked to see them.
//!
//! The camera is opened in one place only: when the student switches it on. It goes off
//! again when the student or the teacher wants that, when somebody else signs in, when
//! the keyboard and mouse are locked, and when the connection ends.

use std::{io, sync::Arc};

use rw_media::{
    Frame,
    camera::{Camera, CameraError},
};
use rw_proto::{CameraId, CameraOptions, MonitorChoice, WallOptions};
use tokio::{
    sync::{Notify, mpsc},
    task::JoinHandle,
};

use crate::{ConsolePort, Platform, SessionId, desk::Order, streams};

/// How far a request has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LensStage {
    /// The PC is finding out whether it has a camera. The student doesn't know yet.
    Looking,
    Asked,
    On,
}

/// What connects the camera here with one console.
pub(crate) struct Lens {
    pub(crate) options: CameraOptions,
    pub(crate) stage: LensStage,
    /// Why there are no pictures although it is on.
    pub(crate) trouble: Option<String>,
    pictures: Option<Pictures>,
}

/// The camera is open for as long as this is here.
struct Pictures(JoinHandle<()>);

impl Drop for Pictures {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Lens {
    pub(crate) fn new(options: CameraOptions) -> Self {
        Self { options, stage: LensStage::Looking, trouble: None, pictures: None }
    }

    pub(crate) fn id(&self) -> CameraId {
        self.options.id
    }

    /// The student has switched the camera on.
    pub(crate) fn switch_on(
        &mut self,
        session: SessionId,
        platform: &Arc<dyn Platform>,
        port: &Arc<dyn ConsolePort>,
        door: mpsc::WeakSender<Order>,
    ) -> io::Result<()> {
        let CameraOptions { id: camera, stream, interval_ms, max_width, max_height, quality } =
            self.options;
        let report = move |reason| {
            if let Some(door) = door.upgrade() {
                let _ = door.blocking_send(Order::CameraTrouble { session, camera, reason });
            }
        };
        let monitor = MonitorChoice::Primary;
        let options = WallOptions { stream, monitor, interval_ms, max_width, max_height, quality };
        let shots = streams::look_through_camera(Arc::clone(platform), interval_ms, report)?;
        let sending = streams::wall(options, shots, Arc::clone(port), Arc::new(Notify::new()));
        self.pictures = Some(Pictures(tokio::spawn(sending)));
        self.stage = LensStage::On;
        Ok(())
    }
}

/// What a PC needs so that its student can be seen.
pub trait Cameras {
    /// Whether there is one. It isn't switched on for that. This may take a moment.
    fn has_camera(&self) -> bool;
    /// Called only once the student has switched the camera on.
    fn open_camera(&self) -> Result<Box<dyn Camera>, CameraError>;
    /// Shows the student what the teacher sees.
    fn show_camera(&self, picture: &Frame);
}
