//! The teacher console: its windows, and what connects them to the console core.

pub mod app;
mod equipment;
mod equipment_words;
pub mod files;
mod found;
mod keys;
mod leaving;
mod lesson;
mod look;
mod monitors;
pub mod own_screen;
pub mod pictures;
mod player;
pub mod practice;
mod programs;
pub mod recording;
mod recording_form;
pub mod recording_keys;
mod recording_words;
mod reports;
mod reports_words;
pub mod room;
mod roster;
mod rules;
mod rules_form;
mod rules_words;
mod run;
mod share;
mod talk;
mod terminal;
mod text_file;
mod times;
mod transfers;

pub use rw_console_ui as ui;
