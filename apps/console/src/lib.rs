//! The teacher console: its windows, and what connects them to the console core.

pub mod app;
mod keys;
mod leaving;
mod lesson;
mod look;
mod monitors;
pub mod own_screen;
pub mod pictures;
pub mod practice;
mod programs;
pub mod room;
mod run;
mod share;
mod talk;

pub use rw_console_ui as ui;
