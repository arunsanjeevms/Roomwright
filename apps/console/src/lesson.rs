//! Getting the class's attention and talking to it: eyes up, the keyboard lock,
//! messages, questions, raised hands and key presses.
//!
//! Everything here goes to whoever is chosen and connected. If nobody is chosen,
//! it goes to everyone who is shown.

use std::rc::Rc;

use jiff::Timestamp;
use rw_console::{ConsoleEvent, KeySequence, LessonSettings, SavedQuestion};
use rw_proto::{
    Command, HelpCommand, Hold, Letter, LetterKind, MOST_CHOICES, MessageId, PublicKey,
    TalkCommand, TeacherHere,
};
use slint::{Model, SharedString};

use crate::{
    app::{App, list, not_done, on},
    keys,
    room::Room,
    talk::{Progress, Sent, attention_in_words, audience_in_words},
    ui::{AnswerState, AnswerView, AudienceView, BarView, QuestionView, SentView, SheetKind},
};

/// How many texts and questions are offered again.
const REMEMBERED: usize = 8;

impl App {
    pub(crate) fn connect_lesson(self: &Rc<Self>) {
        on!(self, on_toggle_eyes_up() => |app| app.toggle_eyes_up(&app.audience()));
        on!(self, on_eyes_up_with(text) => |app| app.eyes_up_with(&text));
        on!(self, on_toggle_lock() => |app| app.toggle_lock(&app.audience()));
        on!(self, on_give_back() => |app| app.give_everything_back());
        on!(self, on_lower_hands() => |app| app.lower_hands());
        on!(self, on_send_message(text, keep_open, lock_input) => |app| {
            app.send_letter(&text, LetterKind::Message { keep_open, lock_input });
        });
        on!(self, on_ask_question(question) => |app| app.ask(&question));
        on!(self, on_open_sent(id) => |app| app.open_sent(&id));
        on!(self, on_take_away() => |app| app.take_away());
        on!(self, on_copy_answers() => |app| app.copy_answers());
        on!(self, on_press_sequence(name, keys) => |app| app.press_sequence(&name, &keys));
        on!(self, on_forget_sequence(index) => |app| app.forget_sequence(index));
        on!(self, on_take_control() => |app| {
            app.look_at_chosen();
            app.with_look(|look| look.take(&app));
        });
    }

    pub(crate) fn audience(&self) -> Vec<PublicKey> {
        self.room.borrow().audience()
    }

    /// Fills in whom the actions reach, and the bar about whoever can't work.
    pub(crate) fn show_audience(&self, room: &Room, now: Timestamp) {
        let audience = room.audience();
        let rules = self.show_rules(room, now);
        let cameras = self.console.cameras();
        let all = |held: fn(&Hold) -> bool| {
            !audience.is_empty() && audience.iter().all(|pc| held(&self.console.hold(pc)))
        };
        self.window.set_audience(AudienceView {
            count: audience.len() as i32,
            label: self.in_words(room, &audience).into(),
            eyes_up: all(|hold| hold.eyes_up.is_some()),
            locked: all(|hold| hold.lock_input),
            hands: audience.iter().filter(|pc| room.has_hand_up(pc)).count() as i32,
            loudest: self.loudest_of(&audience),
            pcs: room.viewers().len() as i32,
            rules: rules.label.into(),
            rules_paused: rules.paused,
            limited: audience.iter().filter_map(|pc| room.minutes_left(pc)).count() as i32,
            recorded: self.is_recorded(room, &audience),
            seen: audience.iter().any(|pc| cameras.contains_key(pc)),
            can_be_seen: audience.iter().any(|pc| self.may_see(pc)),
        });

        let holding = |held: fn(&Hold) -> bool| -> Vec<String> {
            let kept = room.everyone().filter(|pc| held(&self.console.hold(pc)));
            kept.map(|pc| room.label(&pc)).collect()
        };
        let staying = self.talk.borrow().all().iter().filter(|sent| sent.held() > 0).count();
        let attention = attention_in_words(
            &holding(|hold| hold.eyes_up.is_some()),
            &holding(|hold| hold.lock_input),
            staying,
        );
        self.window.set_attention(attention.into());
    }

    pub(crate) fn in_words(&self, room: &Room, audience: &[PublicKey]) -> String {
        let only = match audience {
            [only] => Some(room.label(only)),
            _ => None,
        };
        audience_in_words(only, audience.len(), room.chosen().is_empty())
    }

    // ---- Eyes up and the lock

    pub(crate) fn toggle_eyes_up(&self, pcs: &[PublicKey]) {
        let all_up = pcs.iter().all(|pc| self.console.hold(pc).eyes_up.is_some());
        let text = (!all_up).then(|| self.console.settings().lesson.eyes_up_text);
        self.change_holds(pcs, |hold| hold.eyes_up.clone_from(&text));
        if all_up {
            self.mention_colleagues(pcs, |it| it.eyes_up, "covered");
        }
    }

    /// Asks for eyes up in words that are kept for the next time.
    fn eyes_up_with(&self, text: &str) {
        let text = match text.trim() {
            "" => LessonSettings::default().eyes_up_text,
            text => text.to_owned(),
        };
        self.change_settings(|settings| settings.lesson.eyes_up_text.clone_from(&text));
        self.change_holds(&self.audience(), |hold| hold.eyes_up = Some(text.clone()));
    }

    pub(crate) fn toggle_lock(&self, pcs: &[PublicKey]) {
        let lock_input = !pcs.iter().all(|pc| self.console.hold(pc).lock_input);
        self.change_holds(pcs, |hold| hold.lock_input = lock_input);
        if !lock_input {
            self.mention_colleagues(pcs, |it| it.locks_input, "locked");
        }
    }

    /// Says who else keeps these PCs from working, if anyone does. Otherwise it would
    /// look as if the button did nothing.
    fn mention_colleagues(&self, pcs: &[PublicKey], holds: fn(&TeacherHere) -> bool, how: &str) {
        let held = self.room.borrow().held_by_colleagues(pcs, holds, how);
        if let Some(held) = held {
            self.toast(&held);
        }
    }

    fn change_holds(&self, pcs: &[PublicKey], change: impl Fn(&mut Hold)) {
        for pc in pcs {
            let before = self.console.hold(pc);
            let mut hold = before.clone();
            change(&mut hold);
            if hold != before {
                self.console.set_hold(pc, hold);
            }
        }
        self.redraw();
        self.with_look(|look| look.describe(self));
    }

    /// Ends everything that keeps a student from working, in the whole room and
    /// not only for those who are chosen.
    fn give_everything_back(&self) {
        let everyone: Vec<PublicKey> = self.room.borrow().everyone().collect();
        self.change_holds(&everyone, |hold| *hold = Hold::default());
        let staying: Vec<MessageId> = {
            let talk = self.talk.borrow();
            talk.all().iter().filter(|sent| sent.stays_open()).map(|sent| sent.letter.id).collect()
        };
        for id in staying {
            self.withdraw(id);
        }
        self.stop_sharing_if_it_holds();
        self.redraw();
        self.show_sent();
        self.mention_colleagues(&everyone, |it| it.locks_input || it.eyes_up, "held");
    }

    fn lower_hands(&self) {
        let room = self.room.borrow();
        for pc in room.audience().iter().filter(|pc| room.has_hand_up(pc)) {
            self.console.send(pc, &Command::Talk(TalkCommand::LowerHand));
        }
    }

    // ---- Messages and questions

    /// Fills the dialogs for the class before one of them opens.
    pub(crate) fn lesson_sheet_opening(&self) {
        let lesson = self.console.settings().lesson;
        let texts = |texts: Vec<&String>| list(texts.into_iter().map(SharedString::from).collect());
        let window = &self.window;
        window.set_eyes_up_text(lesson.eyes_up_text.as_str().into());
        window.set_used_messages(texts(lesson.messages.iter().collect()));
        window.set_used_question_texts(texts(lesson.questions.iter().map(|q| &q.text).collect()));
        window.set_used_questions(list(lesson.questions.iter().map(question_view).collect()));
        self.show_sequences();
    }

    fn ask(self: &Rc<Self>, question: &QuestionView) {
        let choices = question.choices.iter().map(|choice| choice.trim().to_owned());
        let choices: Vec<String> = choices.filter(|choice| !choice.is_empty()).collect();
        let (several, own_words) = (question.several && choices.len() > 1, question.own_words);
        if choices.len() < 2 && !(own_words && choices.is_empty()) {
            self.window.set_problem(
                "Give at least two answers to choose from, or let students use their own words."
                    .into(),
            );
            return;
        }
        self.send_letter(&question.text, LetterKind::Question { choices, several, own_words });
    }

    fn send_letter(self: &Rc<Self>, text: &str, kind: LetterKind) {
        let text = text.trim().to_owned();
        let letter = Letter { id: self.next_message_id(), text, kind };
        let audience = self.audience();
        let problem = if letter.text.is_empty() {
            "There is nothing to send yet. Write something first."
        } else if !letter.is_valid() {
            "That is too long. Make it shorter."
        } else if audience.is_empty() {
            NOBODY
        } else {
            ""
        };
        if !problem.is_empty() {
            self.window.set_problem(problem.into());
            return;
        }
        self.talk.borrow_mut().add(letter.clone(), &audience);
        for pc in audience.iter().copied() {
            let answer = self.console.send_letter(&pc, letter.clone());
            let id = letter.id;
            self.run(answer, move |app, result| {
                if let Err(error) = result {
                    let reason = error.to_string();
                    app.note_failure(pc, &reason);
                    app.talk.borrow_mut().missed(id, pc, reason);
                    app.redraw();
                    app.show_sent();
                }
            });
        }
        let to = self.in_words(&self.room.borrow(), &audience);
        self.toast(&format!("Sent to {to}"));
        self.close_sheet();
        self.redraw();
        self.show_sent();
        // Last, because it may have to say that something is wrong.
        self.remember(&letter);
    }

    /// Numbers follow the clock, so a restarted console never uses one again that
    /// is still open on a student's screen.
    fn next_message_id(&self) -> MessageId {
        let now = u64::try_from(Timestamp::now().as_millisecond()).unwrap_or(0);
        let id = now.max(self.last_message.get() + 1);
        self.last_message.set(id);
        MessageId(id)
    }

    /// Offers the text again next time.
    fn remember(&self, letter: &Letter) {
        self.change_settings(|settings| match &letter.kind {
            LetterKind::Message { .. } => {
                put_first(&mut settings.lesson.messages, letter.text.clone());
            }
            LetterKind::Question { choices, several, own_words } => {
                let question = SavedQuestion {
                    text: letter.text.clone(),
                    choices: choices.clone(),
                    several: *several,
                    own_words: *own_words,
                };
                put_first(&mut settings.lesson.questions, question);
            }
        });
    }

    fn withdraw(&self, id: MessageId) {
        let Some(sent) = self.talk.borrow_mut().remove(id) else { return };
        for (pc, _) in &sent.to {
            self.console.withdraw(pc, id);
        }
    }

    // ---- What came back

    /// Takes in what a student did with a message or question.
    pub(crate) fn talk_event(&self, event: &ConsoleEvent) {
        if !self.talk.borrow_mut().apply(event) {
            return;
        }
        self.redraw();
        self.show_sent();
        let (ConsoleEvent::Closed { pc, id } | ConsoleEvent::Answered { pc, id, .. }) = event
        else {
            return;
        };
        let news = {
            let talk = self.talk.borrow();
            let sent = talk.get(*id).filter(|_| self.opened.get() != Some(*id));
            sent.and_then(|sent| news(sent, &self.room.borrow().label(pc)))
        };
        if let Some(news) = news {
            self.toast(&news);
        }
    }

    fn open_sent(&self, id: &str) {
        let id = id.parse().map(MessageId).ok();
        self.opened.set(id);
        self.show_sent();
        if id.is_some() {
            self.window.invoke_open(SheetKind::Sent);
        }
    }

    /// Fills the list in the side panel, and the dialog that shows one of them.
    fn show_sent(&self) {
        let talk = self.talk.borrow();
        self.window.set_sent_list(list(talk.all().iter().map(sent_view).collect()));
        let Some(sent) = self.opened.get().and_then(|id| talk.get(id)) else { return };
        self.window.set_opened(sent_view(sent));
        let bars = sent.bars().into_iter().map(|bar| BarView {
            label: bar.label.into(),
            count: bar.count as i32,
            share: bar.share,
        });
        self.window.set_opened_bars(list(bars.collect()));
        let answers = sent.to.iter().map(|(pc, progress)| {
            let (state, text) = progress_in_words(sent, progress);
            AnswerView { name: self.name_of(pc).into(), text: text.into(), state }
        });
        self.window.set_opened_answers(list(answers.collect()));
    }

    fn name_of(&self, pc: &PublicKey) -> String {
        match self.room.borrow().label(pc) {
            name if name.is_empty() => "A PC you removed".into(),
            name => name,
        }
    }

    /// Takes the open message or question away from every screen and off the list.
    fn take_away(&self) {
        if let Some(id) = self.opened.take() {
            self.withdraw(id);
        }
        self.close_sheet();
        self.redraw();
        self.show_sent();
    }

    /// Puts everyone's answers on the clipboard, ready for a spreadsheet.
    fn copy_answers(&self) {
        let talk = self.talk.borrow();
        let Some(sent) = self.opened.get().and_then(|id| talk.get(id)) else { return };
        let cell = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut table = format!("Student\t{}\r\n", cell(&sent.letter.text));
        for (pc, progress) in &sent.to {
            let (_, text) = progress_in_words(sent, progress);
            table += &format!("{}\t{}\r\n", cell(&self.name_of(pc)), cell(&text));
        }
        match (self.around.copy)(&table) {
            Ok(()) => self.toast("Copied. Paste it into a spreadsheet"),
            Err(problem) => self.toast(&format!("Nothing was copied: {problem}")),
        }
    }

    // ---- Keys

    /// Presses keys at everyone the action reaches. With a name they are kept.
    fn press_sequence(self: &Rc<Self>, name: &str, keys: &str) {
        let audience = self.audience();
        let steps = match keys::parse(keys) {
            Ok(_) if audience.is_empty() => Err(NOBODY.to_owned()),
            steps => steps,
        };
        let steps = match steps {
            Ok(steps) => steps,
            Err(problem) => {
                self.window.set_problem(problem.into());
                return;
            }
        };
        self.close_sheet();
        let name = name.trim();
        if !name.is_empty() {
            let new = KeySequence { name: name.into(), keys: keys.trim().into() };
            self.change_settings(|settings| {
                let sequences = &mut settings.lesson.sequences;
                match sequences.iter_mut().find(|old| old.name == new.name) {
                    Some(old) => *old = new,
                    None => sequences.push(new),
                }
            });
            self.show_sequences();
        }
        let done = format!("Pressed at {}", self.in_words(&self.room.borrow(), &audience));
        let command = Command::Help(HelpCommand::PressKeys(steps));
        self.ask_each(&audience, &command, move |app, failed| {
            app.toast(&if failed.is_empty() { done } else { not_done(&failed) });
        });
    }

    fn forget_sequence(&self, index: i32) {
        self.change_settings(|settings| {
            let index = usize::try_from(index).unwrap_or(usize::MAX);
            if index < settings.lesson.sequences.len() {
                settings.lesson.sequences.remove(index);
            }
        });
        self.show_sequences();
    }

    fn show_sequences(&self) {
        let sequences = self.console.settings().lesson.sequences;
        let names = sequences.iter().map(|sequence| sequence.name.as_str().into()).collect();
        let keys = sequences.iter().map(|sequence| sequence.keys.as_str().into()).collect();
        self.window.set_sequence_names(list(names));
        self.window.set_sequence_keys(list(keys));
        self.with_look(|look| look.show_sequences(self));
    }
}

pub(crate) const NOBODY: &str = "Nobody who is chosen is connected right now.";

/// Puts something at the top of a list of things to offer again.
pub(crate) fn put_first<T: PartialEq>(used: &mut Vec<T>, new: T) {
    used.retain(|old| *old != new);
    used.insert(0, new);
    used.truncate(REMEMBERED);
}

fn question_view(question: &SavedQuestion) -> QuestionView {
    let mut choices: Vec<SharedString> = question.choices.iter().map(SharedString::from).collect();
    let count = choices.len() as i32;
    choices.resize(MOST_CHOICES, SharedString::new());
    QuestionView {
        text: question.text.as_str().into(),
        choices: list(choices),
        count,
        several: question.several,
        own_words: question.own_words,
    }
}

fn sent_view(sent: &Sent) -> SentView {
    let all = sent.to.len().max(1);
    SentView {
        id: sent.letter.id.0.to_string().into(),
        text: sent.letter.text.split_whitespace().collect::<Vec<_>>().join(" ").into(),
        note: sent.summary().into(),
        question: sent.is_question(),
        stays_open: sent.stays_open(),
        share: (all - sent.waiting()) as f32 / all as f32,
    }
}

fn progress_in_words(sent: &Sent, progress: &Progress) -> (AnswerState, String) {
    match progress {
        Progress::Waiting if sent.is_question() => (AnswerState::Waiting, "No answer yet".into()),
        Progress::Waiting if sent.stays_open() => (AnswerState::Waiting, "On the screen".into()),
        Progress::Waiting => (AnswerState::Waiting, "Not closed yet".into()),
        Progress::Read => (AnswerState::Done, "Has read it".into()),
        Progress::Answered(answer) => (AnswerState::Done, sent.answer_in_words(answer)),
        Progress::Missed(reason) => (AnswerState::Missed, format!("Didn't get it: {reason}")),
    }
}

/// What to tell the teacher at once. With a whole class that is only when nobody
/// is left.
fn news(sent: &Sent, name: &str) -> Option<String> {
    match sent.to.as_slice() {
        [(_, Progress::Answered(answer))] => {
            Some(format!("{name} answered: {}", sent.answer_in_words(answer)))
        }
        [(_, Progress::Read)] => Some(format!("{name} has read your message")),
        [_] => None,
        _ if sent.waiting() > 0 => None,
        _ if sent.is_question() => Some("Everyone has answered your question".into()),
        _ => Some("Everyone has read your message".into()),
    }
}

#[cfg(test)]
mod tests {
    use rw_proto::Answer;

    use super::*;

    #[test]
    fn what_was_used_last_is_offered_first() {
        let mut used = Vec::new();
        for text in ["a", "b", "c", "a"] {
            put_first(&mut used, text);
        }
        assert_eq!(used, ["a", "c", "b"]);
        let mut many: Vec<u32> = Vec::new();
        (0..20).for_each(|number| put_first(&mut many, number));
        assert_eq!(many, [19, 18, 17, 16, 15, 14, 13, 12]);
    }

    #[test]
    fn only_news_worth_a_glance_is_told() {
        let (first, second) = (PublicKey([1; 32]), PublicKey([2; 32]));
        let answer = Progress::Answered(Answer { choices: vec![1], text: String::new() });
        let question = |to: Vec<(PublicKey, Progress)>| {
            let choices = vec!["Yes".into(), "No".into()];
            let kind = LetterKind::Question { choices, several: false, own_words: false };
            Sent { letter: Letter { id: MessageId(1), text: "Ready?".into(), kind }, to }
        };
        let one = question(vec![(first, answer.clone())]);
        assert_eq!(news(&one, "Priya").unwrap(), "Priya answered: No");
        let half = question(vec![(first, answer.clone()), (second, Progress::Waiting)]);
        assert_eq!(news(&half, "Priya"), None);
        let all = question(vec![(first, answer.clone()), (second, answer)]);
        assert_eq!(news(&all, "Priya").unwrap(), "Everyone has answered your question");
    }

    #[test]
    fn a_saved_question_leaves_room_for_more_answers() {
        let view = question_view(&SavedQuestion {
            text: "Ready?".into(),
            choices: vec!["Yes".into(), "No".into()],
            ..SavedQuestion::default()
        });
        assert_eq!((view.count, view.choices.row_count()), (2, MOST_CHOICES));
        assert_eq!(view.choices.row_data(1).unwrap(), "No");
        assert_eq!(view.choices.row_data(2).unwrap(), "");
    }
}
