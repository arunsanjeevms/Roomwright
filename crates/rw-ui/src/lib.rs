//! What Roomwright's windows share.
//!
//! The look itself lives in `ui/*.slint`. Each app compiles those files into
//! its own windows, where they are imported as `@rw`. This crate adds the parts
//! that need Rust.

mod handle;
pub mod hands;
pub mod offscreen;

pub use handle::handle_of;
