//! Showing one screen to many students.

use serde::{Deserialize, Serialize};

use crate::{InputEvent, StreamId};

/// How a shared screen appears on a student's PC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareOptions {
    /// Another number every time the console asks for the screen to be shown.
    pub offer: u32,
    /// Its pictures come in this stream, as `ToStudent::Media`.
    pub stream: StreamId,
    /// The student whose screen it is. `None` for the teacher's own.
    pub whose: Option<String>,
    /// Covers the main monitor. Otherwise it is a window beside the student's work.
    pub full_screen: bool,
    pub can_close: bool,
    /// Offers to save what is on show as a picture.
    pub can_save: bool,
    /// The student's own keyboard and mouse rest meanwhile.
    pub lock_input: bool,
    /// The student's keyboard and mouse work on the shared screen.
    pub can_control: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShareCommand {
    /// Opens the shared screen, or changes how it appears. Like everything a
    /// console keeps in place, it ends with the connection.
    Show(ShareOptions),
    Stop,
}

/// What a student does with a shared screen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShareEvent {
    /// They closed what this offer has opened. It needs no more pictures. Answers and
    /// events may overtake each other, so the number tells what they closed.
    Closed(u32),
    /// A picture was missed, so this PC needs a complete one.
    Refresh,
    /// Only counts while the teacher lets this student take over.
    Input(InputEvent),
}
