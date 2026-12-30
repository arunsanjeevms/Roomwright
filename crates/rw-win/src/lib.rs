//! Everything Roomwright asks of Windows.
//!
//! All `unsafe` code outside screen capture lives in this crate, behind safe
//! functions.

pub mod accounts;
pub mod browsers;
pub mod clipboard;
pub mod closing;
pub mod desktop;
pub mod dialogs;
pub mod files;
pub mod firewall;
pub mod folders;
pub mod hardware;
pub mod input;
pub mod internet;
pub mod launch;
pub mod network;
pub mod packing;
pub mod panels;
pub mod place;
pub mod policies;
pub mod power;
pub mod programs;
pub mod registry;
pub mod report;
pub mod resources;
pub mod running;
pub mod secrets;
pub mod service;
pub mod services;
pub mod session;
pub mod sound;
pub mod system;
pub mod terminal;
pub mod tls;
pub mod usage;
pub mod web;

/// A Windows call that failed, and what we were trying to do at the time.
#[derive(Debug, thiserror::Error)]
#[error("{doing}: {source}")]
pub struct WinError {
    pub doing: &'static str,
    pub source: windows::core::Error,
}

pub(crate) trait Doing<T> {
    /// Adds what was being attempted to a failed Windows call.
    fn doing(self, doing: &'static str) -> Result<T, WinError>;
}

impl<T> Doing<T> for windows::core::Result<T> {
    fn doing(self, doing: &'static str) -> Result<T, WinError> {
        self.map_err(|source| WinError { doing, source })
    }
}

/// Text as Windows wants it: UTF-16 with a zero at the end.
pub(crate) fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    text.as_ref().encode_wide().chain([0]).collect()
}
