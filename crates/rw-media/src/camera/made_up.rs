//! A camera that nobody sits in front of.

use std::{thread, time::Duration};

use super::{Camera, CameraError};
use crate::{Frame, TestPattern};

const PACE: Duration = Duration::from_millis(66);

/// Shows a moving test pattern.
pub struct MadeUpCamera {
    pattern: TestPattern,
    step: u64,
}

impl MadeUpCamera {
    pub fn new(seed: u32) -> Self {
        Self { pattern: TestPattern::new(seed, 640, 480), step: 0 }
    }
}

impl Camera for MadeUpCamera {
    fn picture(&mut self) -> Result<Frame, CameraError> {
        thread::sleep(PACE);
        self.step += 1;
        Ok(self.pattern.frame_at(self.step))
    }
}
