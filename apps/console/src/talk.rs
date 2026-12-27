//! What the teacher has sent, and who has read or answered it.

use rw_console::ConsoleEvent;
use rw_proto::{Answer, Letter, LetterKind, MessageId, PublicKey};

/// How far one student is with a message or question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// On its way, or on the student's screen.
    Waiting,
    /// The student has closed it.
    Read,
    Answered(Answer),
    /// It never got there, and why.
    Missed(String),
}

/// One message or question, and everyone it went to.
#[derive(Clone, Debug)]
pub struct Sent {
    pub letter: Letter,
    pub to: Vec<(PublicKey, Progress)>,
}

/// One bar of the chart under a question.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub label: String,
    pub count: usize,
    /// Of everyone who answered, from 0 to 1.
    pub share: f32,
}

impl Sent {
    pub fn is_question(&self) -> bool {
        matches!(self.letter.kind, LetterKind::Question { .. })
    }

    pub fn stays_open(&self) -> bool {
        self.letter.stays_open()
    }

    fn count(&self, wanted: impl Fn(&Progress) -> bool) -> usize {
        self.to.iter().filter(|(_, progress)| wanted(progress)).count()
    }

    pub fn waiting(&self) -> usize {
        self.count(|progress| *progress == Progress::Waiting)
    }

    /// How many have it on their screen until it is taken away.
    pub fn held(&self) -> usize {
        if self.stays_open() { self.waiting() } else { 0 }
    }

    /// How far everyone is, in a few words.
    pub fn summary(&self) -> String {
        let all = self.to.len();
        let missed = self.count(|progress| matches!(progress, Progress::Missed(_)));
        let mut text = if self.is_question() {
            let answered = self.count(|progress| matches!(progress, Progress::Answered(_)));
            format!("{answered} of {all} have answered")
        } else if self.stays_open() {
            let shown = all - missed;
            format!("Open at {shown} of {all} until you take it away")
        } else {
            format!("{} of {all} have read it", self.count(|p| *p == Progress::Read))
        };
        if missed > 0 {
            text += &format!(". {missed} didn't get it");
        }
        text
    }

    /// How often each choice was picked. Answers in the student's own words count
    /// together at the end.
    pub fn bars(&self) -> Vec<Bar> {
        let LetterKind::Question { choices, own_words, .. } = &self.letter.kind else {
            return Vec::new();
        };
        let answers: Vec<&Answer> = self
            .to
            .iter()
            .filter_map(|(_, progress)| match progress {
                Progress::Answered(answer) => Some(answer),
                _ => None,
            })
            .collect();
        let bar = |label: &str, count: usize| Bar {
            label: label.to_owned(),
            count,
            share: if answers.is_empty() { 0.0 } else { count as f32 / answers.len() as f32 },
        };
        let picked = |index: usize| {
            answers.iter().filter(|a| a.choices.iter().any(|c| usize::from(*c) == index)).count()
        };
        let mut bars: Vec<Bar> =
            choices.iter().enumerate().map(|(index, label)| bar(label, picked(index))).collect();
        if *own_words && !choices.is_empty() {
            let written = answers.iter().filter(|answer| !answer.text.trim().is_empty()).count();
            bars.push(bar("In their own words", written));
        }
        bars
    }

    /// What a student answered, in one line.
    pub fn answer_in_words(&self, answer: &Answer) -> String {
        let LetterKind::Question { choices, .. } = &self.letter.kind else {
            return String::new();
        };
        let picked = answer.choices.iter().filter_map(|c| choices.get(usize::from(*c)));
        let picked = picked.map(String::as_str).collect::<Vec<_>>().join(", ");
        let written = answer.text.split_whitespace().collect::<Vec<_>>().join(" ");
        match (picked.is_empty(), written.is_empty()) {
            (false, false) => format!("{picked}: “{written}”"),
            (true, false) => format!("“{written}”"),
            _ => picked,
        }
    }
}

/// Everything sent since the console was opened, newest first.
#[derive(Default)]
pub struct Talk {
    sent: Vec<Sent>,
}

impl Talk {
    pub fn add(&mut self, letter: Letter, to: &[PublicKey]) {
        let to = to.iter().map(|pc| (*pc, Progress::Waiting)).collect();
        self.sent.insert(0, Sent { letter, to });
    }

    pub fn all(&self) -> &[Sent] {
        &self.sent
    }

    pub fn get(&self, id: MessageId) -> Option<&Sent> {
        self.sent.iter().find(|sent| sent.letter.id == id)
    }

    /// Takes it off the list. The PCs have to be told as well.
    pub fn remove(&mut self, id: MessageId) -> Option<Sent> {
        let index = self.sent.iter().position(|sent| sent.letter.id == id)?;
        Some(self.sent.remove(index))
    }

    pub fn missed(&mut self, id: MessageId, pc: PublicKey, reason: String) {
        self.set(id, pc, Progress::Missed(reason));
    }

    /// Notes what a student did. Says whether anything changed.
    pub fn apply(&mut self, event: &ConsoleEvent) -> bool {
        match event {
            ConsoleEvent::Closed { pc, id } => {
                // One that stays comes back by itself if a student closed it
                // while the connection was down.
                let read = self.get(*id).is_some_and(|sent| !sent.stays_open());
                read && self.set(*id, *pc, Progress::Read)
            }
            ConsoleEvent::Answered { pc, id, answer } => {
                // A PC can only pick from what it was offered, but it is the one
                // that says so.
                let fits = self.get(*id).is_some_and(|sent| sent.letter.accepts(answer));
                fits && self.set(*id, *pc, Progress::Answered(answer.clone()))
            }
            _ => false,
        }
    }

    fn set(&mut self, id: MessageId, pc: PublicKey, progress: Progress) -> bool {
        let sent = self.sent.iter_mut().find(|sent| sent.letter.id == id);
        let place = sent.and_then(|sent| sent.to.iter_mut().find(|(other, _)| *other == pc));
        match place {
            Some((_, current)) if *current != progress => {
                *current = progress;
                true
            }
            _ => false,
        }
    }
}

/// Whoever an action reaches. `only` is the name if it is a single student.
pub fn audience_in_words(only: Option<String>, count: usize, everyone: bool) -> String {
    match only {
        Some(name) => name,
        None if everyone => format!("everyone ({count})"),
        None => format!("{count} students"),
    }
}

/// What keeps students from working right now, for the bar above the board.
/// Empty if nothing does.
pub fn attention_in_words(eyes_up: &[String], locked: &[String], held: usize) -> String {
    let who = |names: &[String]| match names {
        [only] => only.clone(),
        many => format!("{} students", many.len()),
    };
    let mut parts = Vec::new();
    if !eyes_up.is_empty() {
        parts.push(format!("Eyes up for {}", who(eyes_up)));
    }
    if !locked.is_empty() {
        parts.push(format!("Mouse and keyboard locked for {}", who(locked)));
    }
    match held {
        0 => {}
        1 => parts.push("A message stays open".to_owned()),
        many => parts.push(format!("{many} messages stay open")),
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(number: u8) -> PublicKey {
        PublicKey([number; 32])
    }

    fn question(id: u64) -> Letter {
        let choices = ["Rain", "Snow", "Hail"].map(String::from).to_vec();
        let kind = LetterKind::Question { choices, several: true, own_words: true };
        Letter { id: MessageId(id), text: "What falls in winter?".into(), kind }
    }

    fn message(id: u64, keep_open: bool) -> Letter {
        let kind = LetterKind::Message { keep_open, lock_input: false };
        Letter { id: MessageId(id), text: "Save your work".into(), kind }
    }

    fn answered(student: u8, id: u64, choices: &[u8], text: &str) -> ConsoleEvent {
        let answer = Answer { choices: choices.to_vec(), text: text.into() };
        ConsoleEvent::Answered { pc: pc(student), id: MessageId(id), answer }
    }

    #[test]
    fn answers_are_counted_and_shown_in_words() {
        let mut talk = Talk::default();
        talk.add(question(7), &[pc(1), pc(2), pc(3), pc(4)]);
        assert_eq!(talk.all()[0].summary(), "0 of 4 have answered");
        assert!(talk.all()[0].bars().iter().all(|bar| bar.count == 0 && bar.share == 0.0));

        assert!(talk.apply(&answered(1, 7, &[1], "")));
        assert!(talk.apply(&answered(2, 7, &[1, 2], "and\n sleet")));
        talk.missed(MessageId(7), pc(4), "the PC is not connected".into());
        let sent = talk.get(MessageId(7)).unwrap();
        assert_eq!(sent.summary(), "2 of 4 have answered. 1 didn't get it");
        assert_eq!(sent.waiting(), 1);
        let bars: Vec<(String, usize, f32)> =
            sent.bars().into_iter().map(|bar| (bar.label, bar.count, bar.share)).collect();
        let expected =
            [("Rain", 0, 0.0), ("Snow", 2, 1.0), ("Hail", 1, 0.5), ("In their own words", 1, 0.5)];
        assert_eq!(bars, expected.map(|(label, count, share)| (label.to_owned(), count, share)));

        let words = |index: usize| match &sent.to[index].1 {
            Progress::Answered(answer) => sent.answer_in_words(answer),
            other => panic!("{other:?}"),
        };
        assert_eq!(words(0), "Snow");
        assert_eq!(words(1), "Snow, Hail: “and sleet”");
    }

    #[test]
    fn answers_that_do_not_fit_are_left_out() {
        let mut talk = Talk::default();
        talk.add(question(7), &[pc(1)]);
        talk.add(message(8, false), &[pc(1)]);
        assert!(!talk.apply(&answered(1, 7, &[9], "")));
        assert!(!talk.apply(&answered(2, 7, &[1], "")));
        assert!(!talk.apply(&answered(1, 8, &[], "hello")));
        assert!(!talk.apply(&answered(1, 99, &[1], "")));
        assert_eq!(talk.get(MessageId(7)).unwrap().waiting(), 1);
    }

    #[test]
    fn messages_say_who_has_read_them() {
        let mut talk = Talk::default();
        talk.add(message(1, false), &[pc(1), pc(2)]);
        talk.add(message(2, true), &[pc(1), pc(2)]);
        let closed = ConsoleEvent::Closed { pc: pc(1), id: MessageId(1) };
        assert!(talk.apply(&closed));
        assert!(!talk.apply(&closed));
        // It is there again as soon as the PC is.
        assert!(!talk.apply(&ConsoleEvent::Closed { pc: pc(1), id: MessageId(2) }));
        // The newest comes first.
        let summaries: Vec<String> = talk.all().iter().map(Sent::summary).collect();
        assert_eq!(summaries, ["Open at 2 of 2 until you take it away", "1 of 2 have read it"]);
        assert_eq!(talk.all().iter().map(Sent::held).collect::<Vec<_>>(), [2, 0]);
        assert_eq!(talk.remove(MessageId(2)).unwrap().to.len(), 2);
        assert!(talk.remove(MessageId(2)).is_none());
        assert_eq!(talk.all().len(), 1);
    }

    #[test]
    fn the_bar_says_who_is_kept_from_working() {
        let names = |names: &[&str]| -> Vec<String> { names.iter().map(|n| (*n).into()).collect() };
        assert_eq!(attention_in_words(&[], &[], 0), "");
        assert_eq!(
            attention_in_words(&names(&["Priya", "Dev"]), &names(&["Dev"]), 1),
            "Eyes up for 2 students · Mouse and keyboard locked for Dev · A message stays open"
        );
        assert_eq!(attention_in_words(&[], &[], 2), "2 messages stay open");
        assert_eq!(audience_in_words(None, 24, true), "everyone (24)");
        assert_eq!(audience_in_words(None, 3, false), "3 students");
        assert_eq!(audience_in_words(Some("Priya".into()), 1, true), "Priya");
    }
}
