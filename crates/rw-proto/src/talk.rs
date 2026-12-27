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

impl Letter {
    /// Whether it makes sense. A console that follows the rules never sends one
    /// that doesn't.
    pub fn is_valid(&self) -> bool {
        let fits = |text: &String| !text.trim().is_empty() && text.len() <= LONGEST_TEXT;
        fits(&self.text)
            && match &self.kind {
                LetterKind::Message { keep_open, lock_input } => *keep_open || !lock_input,
                LetterKind::Question { choices, own_words, .. } => {
                    choices.len() <= MOST_CHOICES
                        && choices.iter().all(fits)
                        && (choices.len() >= 2 || (*own_words && choices.is_empty()))
                }
            }
    }

    /// Whether an answer fits this question.
    pub fn accepts(&self, answer: &Answer) -> bool {
        let LetterKind::Question { choices, several, own_words } = &self.kind else {
            return false;
        };
        let picked = &answer.choices;
        let is_known = |choice: &u8| usize::from(*choice) < choices.len();
        let is_repeated = (1..picked.len()).any(|index| picked[..index].contains(&picked[index]));
        picked.iter().all(is_known)
            && !is_repeated
            && (*several || picked.len() <= 1)
            && (*own_words || answer.text.is_empty())
            && answer.text.len() <= LONGEST_TEXT
            && !(picked.is_empty() && answer.text.trim().is_empty())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    /// Positions in the list of choices.
    pub choices: Vec<u8>,
    pub text: String,
}
