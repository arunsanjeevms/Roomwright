//! Messages, questions and answers.

use serde::{Deserialize, Serialize};

use crate::MessageId;

/// Longer texts are refused, so that one message can't fill a PC's memory.
pub const LONGEST_TEXT: usize = 4000;
pub const MOST_CHOICES: usize = 12;

/// Something the student reads, and perhaps answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Letter {
    pub id: MessageId,
    pub text: String,
    pub kind: LetterKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LetterKind {
    Message {
        /// The student can't close it. It goes when the teacher withdraws it or
        /// disconnects.
        keep_open: bool,
        /// Keyboard and mouse rest while it is open. Only with `keep_open`:
        /// otherwise nobody could close it.
        lock_input: bool,
    },
    Question {
        /// Empty for a question that is answered only in writing.
        choices: Vec<String>,
        several: bool,
        /// Offers a field to write in.
        own_words: bool,
    },
}
