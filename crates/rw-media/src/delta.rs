//! Sends only what changed on a screen, and puts it back together.

mod canvas;
mod encoder;
mod regions;

pub use canvas::{Applied, Canvas};
pub use encoder::DeltaEncoder;
