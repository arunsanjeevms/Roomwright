//! The teacher's voice: for whoever is chosen, or in a conversation with one student.

use std::{collections::HashMap, rc::Rc, time::Duration};

use jiff::Timestamp;
use rw_console::{Call, CallEnd, CallStage, Hears, Voice};
use rw_proto::PublicKey;
use slint::{Timer, TimerMode};

use crate::{
    app::{App, on},
    player::time_text,
    room::Room,
    ui::{VoiceState, VoiceView},
};

/// How often the bar shows anew how loud both sides are.
const LEVELS: Duration = Duration::from_millis(100);
/// Between two looks it falls by no more than this, so that it can be followed.
const FALL: f32 = 0.12;
/// Without these, "Record" would seem to do nothing for a moment.
const STARTING: &str = "The recording is starting";

#[derive(Default)]
pub(crate) struct VoiceWork {
    /// Runs while somebody can be heard.
    levels: Timer,
}

impl App {
    pub(crate) fn connect_voice(self: &Rc<Self>) {
        on!(self, on_speak() => |app| app.speak());
        on!(self, on_talk() => |app| {
            if let [only] = app.room.borrow().chosen_online().as_slice() {
                app.console.call(only);
            }
        });
        on!(self, on_stop_speaking() => |app| app.console.stop_speaking());
        on!(self, on_toggle_mute() => |app| {
            let is_muted = app.console.voice().is_some_and(|voice| voice.is_muted);
            app.console.mute(!is_muted);
        });
        on!(self, on_toggle_voice_record() => |app| {
            let call = app.console.voice().and_then(|voice| voice.call);
            app.console.record_call(call.is_some_and(|call| call.recording.is_none()));
        });
    }

    fn speak(&self) {
        // Those who are away hear it when they come.
        let to = self.room.borrow().viewers();
        if to.is_empty() {
            self.toast("There is nobody to speak to");
        } else if let Err(error) = self.console.speak_to(&to) {
            self.tell("You can't speak to them", &format!("The reason: {error}."));
        }
    }

    /// The student that the teacher is calling or talking with.
    pub(crate) fn student_on_call(&self) -> Option<PublicKey> {
        Some(self.console.voice()?.call?.pc)
    }

    /// Calls this student, or hangs up.
    pub(crate) fn toggle_call_with(&self, pc: &PublicKey) {
        if self.student_on_call() == Some(*pc) {
            self.console.stop_speaking();
        } else {
            self.console.call(pc);
        }
    }

    /// Somebody hears the teacher now or no longer, or a call has got further.
    pub(crate) fn voice_changed(self: &Rc<Self>) {
        let voice = self.console.voice();
        self.room.borrow_mut().set_voices(voice.as_ref().map(states).unwrap_or_default());
        let is_live = voice.is_some_and(|voice| {
            voice.call.is_none_or(|call| matches!(call.stage, CallStage::Talking { .. }))
        });
        let timer = &self.voice.levels;
        if is_live != timer.running() {
            self.window.set_voice_own(0.0);
            self.window.set_voice_theirs(0.0);
            if is_live {
                let app = Rc::downgrade(self);
                timer.start(TimerMode::Repeated, LEVELS, move || {
                    if let Some(app) = app.upgrade() {
                        app.show_levels();
                    }
                });
            } else {
                timer.stop();
            }
        }
        self.redraw();
    }

    fn show_levels(&self) {
        let (own, theirs) = self.console.voice_levels();
        let next = |before: f32, now: u8| (f32::from(now) / 100.0).max(before - FALL);
        self.window.set_voice_own(next(self.window.get_voice_own(), own));
        self.window.set_voice_theirs(next(self.window.get_voice_theirs(), theirs));
    }

    pub(crate) fn call_ended(&self, pc: &PublicKey, why: &CallEnd) {
        let text = why_it_ended(&self.room.borrow().label(pc), why);
        self.toast(&text);
    }

    /// Once a second, for the length of a call.
    pub(crate) fn voice_tick(&self) {
        if self.window.get_voice().talking {
            self.show_voice(&self.room.borrow());
        }
    }

    /// Fills in who hears the teacher.
    pub(crate) fn show_voice(&self, room: &Room) {
        let Some(voice) = self.console.voice() else {
            return self.window.set_voice(VoiceView::default());
        };
        let told = match &voice.call {
            Some(call) => call_in_words(&voice, call, &room.label(&call.pc), Timestamp::now()),
            None => {
                let listeners = voice.listeners.iter().map(|(pc, hears)| Listener {
                    name: room.label(pc),
                    hears,
                    online: room.is_online(pc),
                });
                let mut listeners: Vec<_> = listeners.collect();
                listeners.sort_by(|one, other| one.name.cmp(&other.name));
                speech_in_words(&voice, &listeners)
            }
        };
        let call = voice.call.as_ref();
        self.window.set_voice(VoiceView {
            on: true,
            call: call.is_some(),
            talking: call.is_some_and(|call| call.stage != CallStage::Ringing),
            muted: voice.is_muted,
            recorded: call.is_some_and(|call| call.recording.is_some()),
            warns: told.warns,
            text: told.words.join(" · ").into(),
        });
    }
}

/// What the desks say about it.
fn states(voice: &Voice) -> HashMap<PublicKey, VoiceState> {
    if let Some(call) = &voice.call {
        let state = match call.stage {
            CallStage::Ringing => VoiceState::Calling,
            CallStage::Talking { .. } => VoiceState::Talking,
        };
        return HashMap::from([(call.pc, state)]);
    }
    let deaf = |hears: &Hears| matches!(hears, Hears::At(0) | Hears::Nothing(_));
    let listeners = voice.listeners.iter().filter(|(_, hears)| deaf(hears));
    listeners.map(|(pc, _)| (*pc, VoiceState::Deaf)).collect()
}

/// What the bar says.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Told {
    pub words: Vec<String>,
    /// Something isn't as it should be.
    pub warns: bool,
}

impl Told {
    pub fn say(&mut self, words: impl Into<String>) {
        self.words.push(words.into());
    }

    pub fn warn(&mut self, words: impl Into<String>) {
        self.say(words);
        self.warns = true;
    }
}

struct Listener<'a> {
    name: String,
    hears: &'a Hears,
    online: bool,
}

/// How many hear the teacher, and why the others don't.
fn speech_in_words(voice: &Voice, listeners: &[Listener]) -> Told {
    let mut told = Told::default();
    if let Some(problem) = &voice.problem {
        told.warn(format!("Nobody hears you, because {problem}"));
        return told;
    }
    let names = |wanted: fn(&Listener) -> bool| -> Vec<&str> {
        listeners.iter().filter(|it| wanted(it)).map(|it| it.name.as_str()).collect()
    };
    let hearing = names(|it| matches!(it.hears, Hears::At(1..)));
    let switched_off = names(|it| *it.hears == Hears::At(0));
    let coming = names(|it| *it.hears == Hears::NotYet && it.online);
    let away = names(|it| *it.hears == Hears::NotYet && !it.online);
    let deaf = names(|it| matches!(it.hears, Hears::Nothing(_)));

    told.say(match (hearing.as_slice(), listeners.len()) {
        _ if voice.is_muted => "Your microphone is muted".to_owned(),
        ([], _) => "Nobody hears you yet".to_owned(),
        ([only], 1) => format!("{only} hears you"),
        ([_], all) => format!("1 of {all} students hears you"),
        (many, all) if many.len() == all => format!("{all} students hear you"),
        (many, all) => format!("{} of {all} students hear you", many.len()),
    });
    let several = |many: &[&str], what: &str| format!("{} {what}", many.len());
    match switched_off.as_slice() {
        [] => {}
        [only] => told.warn(format!("{only}'s sound is off")),
        many => told.warn(several(many, "have the sound off")),
    }
    match deaf.as_slice() {
        [] => {}
        [only] => {
            let reason = listeners.iter().find_map(|it| match it.hears {
                Hears::Nothing(reason) => Some(reason.as_str()),
                _ => None,
            });
            told.warn(format!("{only} can't hear you: {}", reason.unwrap_or_default()));
        }
        many => told.warn(several(many, "can't hear you")),
    }
    match coming.as_slice() {
        [] => {}
        // Then the bar has said so already.
        _ if hearing.is_empty() && !voice.is_muted => {}
        [only] => told.say(format!("{only} doesn't hear you yet")),
        many => told.say(several(many, "don't hear you yet")),
    }
    match away.as_slice() {
        [] => {}
        [only] => told.say(format!("{only} isn't connected")),
        many => told.say(several(many, "aren't connected")),
    }
    told
}

fn call_in_words(voice: &Voice, call: &Call, name: &str, now: Timestamp) -> Told {
    let mut told = Told::default();
    let since = match call.stage {
        CallStage::Ringing => {
            told.say(format!("Calling {name}…"));
            told.say("You hear each other once they accept");
            return told;
        }
        CallStage::Talking { since } => since,
    };
    let length = |since: Timestamp| {
        let length = now.as_millisecond().saturating_sub(since.as_millisecond());
        time_text(u64::try_from(length).unwrap_or(0))
    };
    told.say(format!("Talking with {name}"));
    told.say(length(since));
    match (&voice.problem, voice.listeners.get(&call.pc)) {
        (Some(problem), _) => told.warn(format!("They can't hear you, because {problem}")),
        (None, _) if voice.is_muted => told.say("Your microphone is muted"),
        (None, Some(Hears::At(0))) => told.warn("Their sound is off"),
        (None, Some(Hears::Nothing(reason))) => {
            told.warn(format!("They can't hear you: {reason}"));
        }
        (None, _) => {}
    }
    if let Some(reason) = &call.silent_because {
        told.warn(format!("Nothing comes from their microphone: {reason}"));
    }
    if let Some(reason) = &call.unheard_because {
        told.warn(format!("You can't hear them, because {reason}"));
    }
    if let Some(recording) = &call.recording {
        told.say(match recording.since {
            Some(since) => format!("Recorded for {}", length(since)),
            None => STARTING.to_owned(),
        });
    }
    told
}

fn why_it_ended(name: &str, why: &CallEnd) -> String {
    match why {
        CallEnd::Declined => format!("{name} doesn't want to talk right now"),
        CallEnd::NoAnswer => format!("{name} didn't answer"),
        CallEnd::HungUp => format!("{name} hung up"),
        CallEnd::NotFree => {
            format!("The call with {name} ended, because their mouse and keyboard aren't free")
        }
        CallEnd::SignedOut => format!("{name} has signed out, so the call ended"),
        CallEnd::Lost => format!("The connection to {name} was lost, so the call ended"),
        CallEnd::Refused(reason) => format!("{name} can't be called: {reason}"),
    }
}

#[cfg(test)]
mod tests {
    use rw_console::CallRecording;

    use super::*;

    fn speaking() -> Voice {
        Voice { listeners: HashMap::new(), is_muted: false, problem: None, call: None }
    }

    fn told(voice: &Voice, listeners: &[(Hears, bool)]) -> (String, bool) {
        let names = ["Priya", "Dev", "Wren", "Zoe"];
        let listeners = listeners.iter().zip(names);
        let listeners: Vec<_> = listeners
            .map(|((hears, online), name)| Listener { name: name.into(), hears, online: *online })
            .collect();
        let told = speech_in_words(voice, &listeners);
        (told.words.join(" · "), told.warns)
    }

    #[test]
    fn the_bar_says_who_hears_the_teacher_and_why_the_others_do_not() {
        let (here, off) = ((Hears::At(40), true), (Hears::At(0), true));
        let (coming, away) = ((Hears::NotYet, true), (Hears::NotYet, false));
        let broken = (Hears::Nothing("there are no speakers here".into()), true);
        let say = |listeners: &[(Hears, bool)]| told(&speaking(), listeners);
        let fine = |text: &str| (text.to_owned(), false);
        let warning = |text: &str| (text.to_owned(), true);

        assert_eq!(say(std::slice::from_ref(&here)), fine("Priya hears you"));
        assert_eq!(say(&[here.clone(), here.clone()]), fine("2 students hear you"));
        assert_eq!(say(&[coming.clone(), coming.clone()]), fine("Nobody hears you yet"));
        assert_eq!(
            say(&[here.clone(), here.clone(), coming.clone(), away]),
            fine("2 of 4 students hear you · Wren doesn't hear you yet · Zoe isn't connected")
        );
        assert_eq!(
            say(&[here.clone(), off.clone(), broken.clone()]),
            warning(
                "1 of 3 students hears you · Dev's sound is off · \
                 Wren can't hear you: there are no speakers here"
            )
        );
        assert_eq!(
            say(&[off.clone(), off, broken.clone(), broken]),
            warning("Nobody hears you yet · 2 have the sound off · 2 can't hear you")
        );

        let muted = Voice { is_muted: true, ..speaking() };
        assert_eq!(
            told(&muted, &[here.clone(), coming]),
            fine("Your microphone is muted · Dev doesn't hear you yet")
        );
        let problem = Some("there is no microphone here".into());
        assert_eq!(
            told(&Voice { problem, ..speaking() }, &[here]),
            warning("Nobody hears you, because there is no microphone here")
        );
    }

    #[test]
    fn a_conversation_says_how_it_is_going() {
        let at = |second: i64| Timestamp::from_millisecond(second * 1000).unwrap();
        let mut call = Call {
            pc: PublicKey([1; 32]),
            stage: CallStage::Ringing,
            silent_because: None,
            unheard_because: None,
            recording: None,
        };
        let say = |voice: &Voice, call: &Call| {
            let told = call_in_words(voice, call, "Priya", at(200));
            (told.words.join(" · "), told.warns)
        };
        let mut voice = speaking();
        assert_eq!(
            say(&voice, &call),
            ("Calling Priya… · You hear each other once they accept".into(), false)
        );

        call.stage = CallStage::Talking { since: at(66) };
        assert_eq!(say(&voice, &call), ("Talking with Priya · 2:14".into(), false));
        call.recording = Some(CallRecording { since: None, bytes: 0 });
        assert_eq!(
            say(&voice, &call),
            ("Talking with Priya · 2:14 · The recording is starting".into(), false)
        );
        call.recording = Some(CallRecording { since: Some(at(195)), bytes: 900 });
        assert_eq!(
            say(&voice, &call),
            ("Talking with Priya · 2:14 · Recorded for 0:05".into(), false)
        );

        call.recording = None;
        voice.listeners.insert(call.pc, Hears::At(0));
        call.silent_because = Some("there is no microphone here".into());
        call.unheard_because = Some("the sound is off here".into());
        assert_eq!(
            say(&voice, &call),
            (
                "Talking with Priya · 2:14 · Their sound is off · Nothing comes from their \
                 microphone: there is no microphone here · You can't hear them, because the \
                 sound is off here"
                    .into(),
                true
            )
        );
    }

    #[test]
    fn a_desk_shows_who_is_called_and_who_hears_nothing() {
        let [first, second, third] = [1, 2, 3].map(|key| PublicKey([key; 32]));
        let mut voice = speaking();
        voice.listeners = HashMap::from([
            (first, Hears::At(30)),
            (second, Hears::At(0)),
            (third, Hears::Nothing("broken".into())),
        ]);
        assert_eq!(
            states(&voice),
            HashMap::from([(second, VoiceState::Deaf), (third, VoiceState::Deaf)])
        );
        voice.call = Some(Call {
            pc: second,
            stage: CallStage::Ringing,
            silent_because: None,
            unheard_because: None,
            recording: None,
        });
        assert_eq!(states(&voice), HashMap::from([(second, VoiceState::Calling)]));
    }
}
