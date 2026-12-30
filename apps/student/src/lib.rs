//! What runs on a student PC.
//!
//! `roomwright-student.exe` is a Windows service that owns the network and the
//! keys. It starts `roomwright-agent.exe` in the session of whoever is signed in,
//! which looks at the screen and shows the student what is going on.

pub mod agent;
mod disk;
pub mod machine;
mod platform;
mod screen;
pub mod service;
pub mod setup;
mod shared;
mod windows;
mod words;
mod workplaces;

pub use platform::{Practice, RealPc};
pub use rw_student_ui as ui;
pub use shared::View;
pub use windows::{OnlyDrawn, SceneInbox, StudentWindows, Surroundings};
