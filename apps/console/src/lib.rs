//! The teacher console: its windows, and what connects them to the console core.

pub mod app;
mod keys;
mod lesson;
mod look;
mod monitors;
pub mod own_screen;
pub mod pictures;
pub mod practice;
pub mod room;
mod share;
mod talk;

pub use rw_console_ui as ui;
