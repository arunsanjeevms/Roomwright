//! The teacher side of Roomwright, without its windows.
//!
//! [`Console`] keeps every known PC connected and reports what happens as
//! [`ConsoleEvent`]s. [`ConsoleHandle`] is what the interface uses to act.
//! Nothing here depends on the interface, so tests drive exactly the code the
//! teacher uses.

mod console;
mod session;
mod settings;
mod share;
mod wake;

pub use console::{
    AddError, Console, ConsoleConfig, ConsoleError, ConsoleEvent, ConsoleHandle, LinkState,
    MediaHandler, RequestError,
};
pub use rw_store::{ActionRecord, LoggedAction, Outcome};
pub use settings::{
    Colours, ConsoleSettings, Enrolment, KeySequence, KnownPc, LessonSettings, OpenedThing, Place,
    RunSettings, SavedQuestion, ViewSettings, WindowPlace,
};
pub use share::{OpenScreen, Seat, ShareLook, ShareSource, Sharing};
