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

    /// Whether the student can only wait for it to be taken away.
    pub fn stays_open(&self) -> bool {
        matches!(self.kind, LetterKind::Message { keep_open: true, .. })
    }

    /// Whether the student can't type anything while it is open.
    pub fn locks_input(&self) -> bool {
        matches!(self.kind, LetterKind::Message { lock_input: true, .. })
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TalkCommand {
    /// Shows a message or question. One with the same ID is replaced.
    Send(Letter),
    Withdraw(MessageId),
    /// Takes the student's hand down, once they have been helped.
    LowerHand,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(choices: &[&str], several: bool, own_words: bool) -> Letter {
        let choices = choices.iter().map(|&choice| choice.to_owned()).collect();
        let kind = LetterKind::Question { choices, several, own_words };
        Letter { id: MessageId(1), text: "Why does it rain?".into(), kind }
    }

    fn answer(choices: &[u8], text: &str) -> Answer {
        Answer { choices: choices.to_vec(), text: text.into() }
    }

    #[test]
    fn a_message_nobody_can_close_is_the_only_one_that_may_lock() {
        let message = |keep_open, lock_input| {
            let kind = LetterKind::Message { keep_open, lock_input };
            Letter { id: MessageId(1), text: "Save your work".into(), kind }.is_valid()
        };
        assert!(message(false, false) && message(true, false) && message(true, true));
        assert!(!message(false, true));
    }

    #[test]
    fn questions_need_a_way_to_answer() {
        assert!(question(&["Yes", "No"], false, false).is_valid());
        assert!(question(&[], false, true).is_valid());
        assert!(!question(&[], false, false).is_valid());
        assert!(!question(&["Only one"], false, true).is_valid());
        assert!(!question(&["Yes", " "], false, false).is_valid());
        assert!(!question(&["x"; MOST_CHOICES + 1], false, false).is_valid());
    }

    #[test]
    fn only_answers_that_fit_are_accepted() {
        let one = question(&["Yes", "No"], false, false);
        assert!(one.accepts(&answer(&[1], "")));
        for wrong in [answer(&[], ""), answer(&[2], ""), answer(&[0, 1], ""), answer(&[0], "but")] {
            assert!(!one.accepts(&wrong), "{wrong:?}");
        }
        let many = question(&["A", "B", "C"], true, true);
        assert!(many.accepts(&answer(&[2, 0], "and why")));
        assert!(many.accepts(&answer(&[], "none of them")));
        assert!(!many.accepts(&answer(&[1, 1], "")));
        assert!(!many.accepts(&answer(&[], "  ")));
    }
}
