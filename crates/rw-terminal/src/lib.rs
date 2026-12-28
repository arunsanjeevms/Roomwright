//! What a command line shows, without a window to show it in.
//!
//! Programs write text mixed with instructions, such as "red from here on" or "to
//! the start of row 5". A [`Terminal`] follows them and always knows what every
//! place on the screen looks like. It also says what a program expects when a key
//! is pressed.
//!
//! The instructions are the ones that xterm made common and that Windows uses
//! between a command line and whatever shows it. Anything unknown is skipped, and
//! nothing a program writes can reach further than this screen: not the clipboard,
//! and no file.

mod cell;
mod keys;
mod parser;
mod screen;

pub use cell::{Colour, Letters, Style};
pub use keys::{Held, Key};
pub use screen::{Place, Run, Size, Terminal};
