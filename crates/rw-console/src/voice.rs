//! The teacher's voice, for many students or for one who talks back.
//!
//! What the microphone here hears is packed once, and everyone gets the same packets. A
//! PC that can't keep up misses a moment, and nobody else waits for it. A student is
//! heard only in a conversation, which begins when they accept it.

use std::{
    collections::{HashMap, VecDeque},
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use jiff::Timestamp;
use rw_link::LinkSender;
use rw_media::voice::{
    DefaultMicrophone, DefaultSpeaker, Ear, Microphone, Moment, Mouth, Open, SILENCE, SoundError,
    Speaker, level,
};
use rw_proto::{
    CallId, Command, HungUp, PublicKey, ToStudent, VoiceCommand, VoiceEvent, VoicePacket, encode,
    frame::Channel,
};

use crate::{
    ConsoleEvent, ConsoleHandle, RequestError,
    console::{Shared, lock},
    session::Session,
    voice_tape::VoiceTape,
};

/// How long a student has to accept a call.
const RINGING: Duration = Duration::from_secs(45);
/// Moments of the teacher's own voice that wait to be recorded together with the
/// student's.
const WAITING: usize = 6;

/// The microphone and loudspeakers of the teacher's PC.
#[derive(Clone)]
pub struct Sound {
    pub microphone: Open<dyn Microphone>,
    pub speaker: Open<dyn Speaker>,
}

impl Sound {
    /// Those that Windows uses for calls. They are opened only while they are needed.
    pub fn of_this_pc() -> Self {
        Self {
            microphone: Arc::new(|| Ok(Box::new(DefaultMicrophone::open()?))),
            speaker: Arc::new(|| Ok(Box::new(DefaultSpeaker::open()?))),
        }
    }

    pub fn none() -> Self {
        Self {
            microphone: Arc::new(|| Err(SoundError::NoMicrophone)),
            speaker: Arc::new(|| Err(SoundError::NoSpeaker)),
        }
    }
}

/// How well somebody hears the teacher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hears {
    /// The PC isn't connected, nobody is signed in there, or it hasn't answered yet.
    NotYet,
    /// At this volume in percent, which is 0 while the sound is off there.
    At(u8),
    /// Not at all, and why.
    Nothing(String),
}

/// How far a call has got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallStage {
    Ringing,
    Talking { since: Timestamp },
}

/// What becomes of a recording of a conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallRecording {
    /// `None` until the file has begun.
    pub since: Option<Timestamp>,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub pc: PublicKey,
    pub stage: CallStage,
    /// Why nothing comes from the student's microphone.
    pub silent_because: Option<String>,
    /// Why the student can't be heard here.
    pub unheard_because: Option<String>,
    pub recording: Option<CallRecording>,
}

/// Who hears the teacher at the moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voice {
    pub listeners: HashMap<PublicKey, Hears>,
    pub is_muted: bool,
    /// Why nothing comes from the microphone here.
    pub problem: Option<String>,
    /// `None` while the teacher only speaks.
    pub call: Option<Call>,
}

/// Why a call came to its end without the teacher hanging up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallEnd {
    /// The student didn't want to talk.
    Declined,
    NoAnswer,
    HungUp,
    /// The student's keyboard and mouse were locked or in use by a teacher, so the student
    /// couldn't have decided by themselves.
    NotFree,
    SignedOut,
    /// The connection to the PC was lost.
    Lost,
    /// The PC couldn't ask the student.
    Refused(String),
}

struct Listener {
    hears: Hears,
    /// The connection to send to, once the PC has agreed.
    link: Option<(u64, LinkSender)>,
}

impl Listener {
    fn new() -> Self {
        Self { hears: Hears::NotYet, link: None }
    }
}

/// Everyone who should hear the teacher. The microphone's thread shares it with the core.
type Crowd = Arc<Mutex<HashMap<PublicKey, Listener>>>;

/// Brings both voices of a conversation together.
#[derive(Default)]
struct Reel {
    own: VecDeque<Moment>,
    tape: Option<VoiceTape>,
}

impl Reel {
    /// The teacher has said something.
    fn say(&mut self, moment: &Moment) {
        if self.tape.is_some() {
            self.own.push_back(*moment);
            // The two devices never keep quite the same time.
            if self.own.len() > WAITING {
                self.own.pop_front();
            }
        }
    }

    /// The student was heard, or was silent. This sets the pace.
    fn hear(&mut self, moment: &Moment) {
        if let Some(tape) = &self.tape {
            tape.add(&self.own.pop_front().unwrap_or(SILENCE), moment);
        }
    }

    fn change(&mut self, tape: Option<VoiceTape>) {
        self.own.clear();
        self.tape = tape;
    }
}

struct Talk {
    pc: PublicKey,
    stage: CallStage,
    ear: Option<Ear>,
    reel: Arc<Mutex<Reel>>,
    is_recorded: bool,
    silent_because: Option<String>,
    unheard_because: Option<String>,
}

/// The teacher's voice, as the core keeps it.
pub(crate) struct Line {
    id: CallId,
    crowd: Crowd,
    /// Listens to the teacher for as long as it is here.
    mouth: Option<Mouth>,
    problem: Option<String>,
    talk: Option<Talk>,
}

/// How loud both sides are right now, from 0 to 100.
#[derive(Default)]
pub(crate) struct Levels {
    own: AtomicU8,
    theirs: AtomicU8,
}

impl Line {
    fn new(id: CallId, to: impl IntoIterator<Item = PublicKey>) -> Self {
        let crowd = to.into_iter().map(|pc| (pc, Listener::new())).collect();
        Self { id, crowd: Arc::new(Mutex::new(crowd)), mouth: None, problem: None, talk: None }
    }

    pub(crate) fn forget(&self, pc: &PublicKey) {
        lock(&self.crowd).remove(pc);
    }

    /// Whatever is for this PC goes over that connection from now on.
    fn connect(&self, pc: &PublicKey, session: &Session) {
        if let Some(listener) = lock(&self.crowd).get_mut(pc) {
            listener.link = Some((session.id(), session.link()));
        }
    }

    fn is_with(&self, pc: &PublicKey, call: CallId) -> bool {
        self.id == call && lock(&self.crowd).contains_key(pc)
    }

    fn talk_with(&mut self, pc: &PublicKey, call: CallId) -> Option<&mut Talk> {
        self.talk.as_mut().filter(|talk| self.id == call && talk.pc == *pc)
    }
}

/// Everyone gets the same bytes. Only their encryption differs.
fn send_to_all(crowd: &Crowd, call: CallId, sound: Vec<u8>) {
    let packet = ToStudent::Voice(VoicePacket { call, sound: sound.into() });
    let Ok(bytes) = encode(&packet) else { return };
    let bytes = Bytes::from(bytes);
    for listener in lock(crowd).values() {
        if let Some((_, link)) = &listener.link {
            // Who is still busy with the last moments misses this one.
            let _ = link.try_send(Channel::Voice, bytes.clone());
        }
    }
}

impl Shared {
    fn listen_to_teacher(self: &Arc<Self>, line: &mut Line) -> io::Result<()> {
        let (weak, call) = (Arc::downgrade(self), line.id);
        let report = move |problem| {
            let Some(shared) = weak.upgrade() else { return };
            if let Some(line) = lock(&shared.voice).as_mut().filter(|line| line.id == call) {
                line.problem = problem;
            }
            shared.emit(ConsoleEvent::VoiceChanged);
        };
        let (crowd, levels) = (Arc::clone(&line.crowd), Arc::clone(&self.levels));
        let reel = line.talk.as_ref().map(|talk| Arc::clone(&talk.reel));
        let said = move |moment: &Moment, packet| {
            levels.own.store(level(moment), Ordering::Relaxed);
            if let Some(reel) = &reel {
                lock(reel).say(moment);
            }
            send_to_all(&crowd, call, packet);
        };
        line.mouth = Some(Mouth::start(Arc::clone(&self.sound.microphone), report, said)?);
        Ok(())
    }

    fn listen_to_student(
        self: &Arc<Self>,
        call: CallId,
        reel: &Arc<Mutex<Reel>>,
    ) -> io::Result<Ear> {
        let weak = Arc::downgrade(self);
        let report = move |volume: Result<u8, String>| {
            let Some(shared) = weak.upgrade() else { return };
            if let Some(line) = lock(&shared.voice).as_mut().filter(|line| line.id == call)
                && let Some(talk) = &mut line.talk
            {
                talk.unheard_because = match volume {
                    Ok(0) => Some("the sound is off here".into()),
                    Ok(_) => None,
                    Err(reason) => Some(reason),
                };
            }
            shared.emit(ConsoleEvent::VoiceChanged);
        };
        let (levels, reel) = (Arc::clone(&self.levels), Arc::clone(reel));
        let played = move |moment: &Moment| {
            levels.theirs.store(level(moment), Ordering::Relaxed);
            lock(&reel).hear(moment);
        };
        Ear::start(Arc::clone(&self.sound.speaker), report, played)
    }

    /// Asks a PC to play what the teacher says, now and after every reconnection.
    fn ask_to_hear(self: &Arc<Self>, pc: &PublicKey, line: &Line) {
        let Some(session) = self.sessions().get(pc).cloned() else { return };
        let command = Command::Voice(VoiceCommand::Speak(line.id));
        let submitted = session.submit(&command);
        let (shared, crowd, pc) = (Arc::clone(self), Arc::clone(&line.crowd), *pc);
        self.runtime.spawn(async move {
            let result = session.finish(&shared, submitted).await;
            if let Some(listener) = lock(&crowd).get_mut(&pc) {
                match result {
                    Ok(_) => listener.link = Some((session.id(), session.link())),
                    // It is asked again when it's back.
                    Err(RequestError::Offline) => return,
                    Err(error) => listener.hears = Hears::Nothing(error.to_string()),
                }
            }
            shared.emit(ConsoleEvent::VoiceChanged);
        });
    }

    pub(crate) fn ask_for_voice(self: &Arc<Self>, pc: &PublicKey) {
        let voice = lock(&self.voice);
        let Some(line) = voice.as_ref().filter(|line| line.talk.is_none()) else { return };
        if lock(&line.crowd).contains_key(pc) {
            self.ask_to_hear(pc, line);
        }
    }

    fn ring(self: &Arc<Self>, pc: PublicKey, call: CallId) {
        let Some(session) = self.sessions().get(&pc).cloned() else {
            let shared = Arc::clone(self);
            // Whoever asked still holds the line.
            self.runtime.spawn(async move { shared.end_call(&pc, call, CallEnd::Lost) });
            return;
        };
        let submitted = session.submit(&Command::Voice(VoiceCommand::Call(call)));
        let shared = Arc::clone(self);
        self.runtime.spawn(async move {
            match session.finish(&shared, submitted).await {
                // If this connection ends, so does the call.
                Ok(_) => {
                    let voice = lock(&shared.voice);
                    if let Some(line) = voice.as_ref().filter(|line| line.is_with(&pc, call)) {
                        line.connect(&pc, &session);
                    }
                }
                Err(RequestError::Offline) => return shared.end_call(&pc, call, CallEnd::Lost),
                Err(error) => {
                    return shared.end_call(&pc, call, CallEnd::Refused(error.to_string()));
                }
            }
            let shared = {
                let weak = Arc::downgrade(&shared);
                drop(shared);
                tokio::time::sleep(RINGING).await;
                weak.upgrade()
            };
            let Some(shared) = shared else { return };
            let is_ringing = lock(&shared.voice).as_mut().is_some_and(|line| {
                line.talk_with(&pc, call).is_some_and(|talk| talk.stage == CallStage::Ringing)
            });
            if is_ringing {
                shared.send(&pc, &Command::Voice(VoiceCommand::End(call)));
                shared.end_call(&pc, call, CallEnd::NoAnswer);
            }
        });
    }

    /// The call is over, and not because the teacher wanted it.
    fn end_call(&self, pc: &PublicKey, call: CallId, why: CallEnd) {
        let ended = {
            let mut voice = lock(&self.voice);
            voice.take_if(|line| line.talk_with(pc, call).is_some())
        };
        if ended.is_none() {
            return;
        }
        let word = match &why {
            CallEnd::Declined => Some("voice.declined"),
            CallEnd::NoAnswer => Some("voice.no-answer"),
            CallEnd::HungUp => Some("voice.hung-up"),
            // These are in the log already, or nobody's doing.
            CallEnd::NotFree | CallEnd::SignedOut | CallEnd::Lost | CallEnd::Refused(_) => None,
        };
        if let Some(word) = word {
            self.note_call(pc, word);
        }
        self.emit(ConsoleEvent::CallEnded { pc: *pc, why });
        self.emit(ConsoleEvent::VoiceChanged);
    }

    fn note_call(&self, pc: &PublicKey, action: &str) {
        let (actor, target) = {
            let settings = self.settings();
            let name = settings.pc(pc).map(|pc| pc.name.clone()).unwrap_or_default();
            (settings.display_name.clone(), name)
        };
        self.note(actor, target, action);
    }

    pub(crate) fn heard_about_voice(self: &Arc<Self>, pc: &PublicKey, event: VoiceEvent) {
        let mut voice = lock(&self.voice);
        let Some(line) = voice.as_mut() else { return };
        match event {
            VoiceEvent::Accepted(call) => {
                let Some(talk) = line.talk_with(pc, call) else { return };
                if talk.stage != CallStage::Ringing {
                    return;
                }
                talk.stage = CallStage::Talking { since: Timestamp::now() };
                let ear = self.listen_to_student(call, &talk.reel);
                let heard = ear.map(|ear| talk.ear = Some(ear));
                if let Err(error) = heard.and_then(|()| self.listen_to_teacher(line)) {
                    tracing::error!(%error, "a conversation could not begin");
                    drop(voice);
                    self.send(pc, &Command::Voice(VoiceCommand::End(call)));
                    self.end_call(pc, call, CallEnd::Refused(error.to_string()));
                    return;
                }
                if let Some(session) = self.sessions().get(pc) {
                    line.connect(pc, session);
                }
                self.note_call(pc, "voice.accepted");
            }
            VoiceEvent::Ended { call, why } => {
                let Some(talk) = line.talk_with(pc, call) else { return };
                let was_ringing = talk.stage == CallStage::Ringing;
                drop(voice);
                let why = match why {
                    HungUp::ByStudent if was_ringing => CallEnd::Declined,
                    HungUp::ByStudent => CallEnd::HungUp,
                    HungUp::NotFree => CallEnd::NotFree,
                    HungUp::SignedOut => CallEnd::SignedOut,
                    HungUp::Broken(reason) => CallEnd::Refused(reason),
                };
                return self.end_call(pc, call, why);
            }
            VoiceEvent::Heard { call, volume } => {
                if !line.is_with(pc, call) {
                    return;
                }
                if let Some(listener) = lock(&line.crowd).get_mut(pc) {
                    listener.hears = volume.map_or_else(Hears::Nothing, Hears::At);
                }
            }
            VoiceEvent::Microphone { call, problem } => {
                let Some(talk) = line.talk_with(pc, call) else { return };
                talk.silent_because = problem;
            }
        }
        drop(voice);
        self.emit(ConsoleEvent::VoiceChanged);
    }

    /// The student has said something.
    pub(crate) fn heard_student(&self, pc: &PublicKey, packet: &VoicePacket) {
        if let Some(line) = lock(&self.voice).as_mut()
            && let Some(talk) = line.talk_with(pc, packet.call)
            && let Some(ear) = &talk.ear
        {
            ear.hear(&packet.sound);
        }
    }

    /// A connection has ended. `was_current` says that no newer one took over.
    pub(crate) fn left_voice(&self, pc: &PublicKey, connection: u64, was_current: bool) {
        let lost = {
            let voice = lock(&self.voice);
            let Some(line) = voice.as_ref() else { return };
            let mut crowd = lock(&line.crowd);
            let Some(listener) = crowd.get_mut(pc) else { return };
            let is_theirs = listener.link.as_ref().is_some_and(|(id, _)| *id == connection);
            if !is_theirs && !was_current {
                return;
            }
            *listener = Listener::new();
            line.talk.as_ref().map(|_| line.id)
        };
        match lost {
            // Whoever is back has to be asked again.
            Some(call) => self.end_call(pc, call, CallEnd::Lost),
            None => self.emit(ConsoleEvent::VoiceChanged),
        }
    }

    /// Ends whatever there is. Returns whether there was anything.
    fn stop_voice(self: &Arc<Self>, voice: &mut Option<Line>) -> bool {
        let Some(line) = voice.take() else { return false };
        let pcs: Vec<PublicKey> = lock(&line.crowd).keys().copied().collect();
        for pc in pcs {
            self.send(&pc, &Command::Voice(VoiceCommand::End(line.id)));
        }
        true
    }

    /// The student's PC knows about the recording, so it can begin.
    fn start_tape(self: &Arc<Self>, pc: &PublicKey, call: CallId) {
        let (settings, known) = {
            let settings = self.settings();
            (settings.recording.clone(), settings.pc(pc).cloned())
        };
        let user = self.sessions().get(pc).and_then(|session| session.user()).unwrap_or_default();
        let mut voice = lock(&self.voice);
        let talk = voice.as_mut().and_then(|line| line.talk_with(pc, call));
        let Some((talk, known)) = talk.filter(|talk| talk.is_recorded).zip(known) else { return };
        let order = self.recording_order(&known, &user, &settings, settings.encrypt);
        let (weak, pc) = (Arc::downgrade(self), *pc);
        let changed = move || {
            if let Some(shared) = weak.upgrade() {
                shared.tape_changed(&pc, call);
            }
        };
        match VoiceTape::start(order, Box::new(changed), self.whole()) {
            Ok(tape) => lock(&talk.reel).change(Some(tape)),
            Err(error) => tracing::error!(%error, "a conversation can't be recorded"),
        }
    }

    /// A recording has begun or ended. If it can't go on, the student must not be told
    /// that it does.
    fn tape_changed(self: &Arc<Self>, pc: &PublicKey, call: CallId) {
        let problem = {
            let mut voice = lock(&self.voice);
            let talk = voice.as_mut().and_then(|line| line.talk_with(pc, call));
            talk.and_then(|talk| {
                let mut reel = lock(&talk.reel);
                let problem = reel.tape.as_ref()?.tape().problem?;
                reel.change(None);
                talk.is_recorded = false;
                Some(problem)
            })
        };
        if let Some(reason) = problem {
            // Not from this thread, which has no runtime of its own.
            let _runtime = self.runtime.enter();
            self.send(pc, &Command::Voice(VoiceCommand::Record { call, on: false }));
            self.emit(ConsoleEvent::Failed { pc: *pc, action: "voice.record.start", reason });
        }
        self.emit(ConsoleEvent::VoiceChanged);
        self.emit(ConsoleEvent::RecordingChanged);
    }
}

impl ConsoleHandle {
    /// Speaks to these students, in place of anything before. PCs that are away hear it
    /// when they are back. The microphone here is on from now on.
    pub fn speak_to(&self, pcs: &[PublicKey]) -> io::Result<()> {
        let shared = &self.shared;
        let mut voice = lock(&shared.voice);
        if shared.is_closing() {
            return Ok(());
        }
        shared.stop_voice(&mut voice);
        let mut line = Line::new(shared.next_call(), pcs.iter().copied());
        shared.listen_to_teacher(&mut line)?;
        for pc in pcs {
            shared.ask_to_hear(pc, &line);
        }
        *voice = Some(line);
        drop(voice);
        shared.emit(ConsoleEvent::VoiceChanged);
        Ok(())
    }

    /// Asks a student for a conversation, in place of anything before. The microphone
    /// here goes on when they accept.
    pub fn call(&self, pc: &PublicKey) {
        let shared = &self.shared;
        let mut voice = lock(&shared.voice);
        if shared.is_closing() {
            return;
        }
        shared.stop_voice(&mut voice);
        let id = shared.next_call();
        let talk = Talk {
            pc: *pc,
            stage: CallStage::Ringing,
            ear: None,
            reel: Arc::default(),
            is_recorded: false,
            silent_because: None,
            unheard_because: None,
        };
        *voice = Some(Line { talk: Some(talk), ..Line::new(id, [*pc]) });
        shared.ring(*pc, id);
        drop(voice);
        shared.emit(ConsoleEvent::VoiceChanged);
    }

    /// Stops speaking, or ends the call.
    pub fn stop_speaking(&self) {
        let stopped = self.shared.stop_voice(&mut lock(&self.shared.voice));
        if stopped {
            self.shared.emit(ConsoleEvent::VoiceChanged);
        }
    }

    /// Turns the teacher's microphone off for a while, and on again.
    pub fn mute(&self, muted: bool) {
        if let Some(mouth) = lock(&self.shared.voice).as_ref().and_then(|line| line.mouth.as_ref())
        {
            mouth.mute(muted);
            self.shared.levels.own.store(0, Ordering::Relaxed);
        }
        self.shared.emit(ConsoleEvent::VoiceChanged);
    }

    /// Records the conversation from now on, or no longer. It begins once the student's
    /// PC shows it.
    pub fn record_call(&self, on: bool) {
        let shared = &self.shared;
        let mut voice = lock(&shared.voice);
        let Some(line) = voice.as_mut() else { return };
        let call = line.id;
        let Some(talk) = &mut line.talk else { return };
        if talk.is_recorded == on || talk.stage == CallStage::Ringing {
            return;
        }
        talk.is_recorded = on;
        if !on {
            lock(&talk.reel).change(None);
        }
        let pc = talk.pc;
        drop(voice);
        let answer = self.request(&pc, Command::Voice(VoiceCommand::Record { call, on }));
        let shared = Arc::clone(shared);
        self.shared.runtime.spawn(async move {
            match answer.await {
                Ok(_) if on => shared.start_tape(&pc, call),
                Ok(_) => {}
                Err(error) => {
                    let mut voice = lock(&shared.voice);
                    if let Some(talk) = voice.as_mut().and_then(|line| line.talk_with(&pc, call)) {
                        talk.is_recorded = false;
                    }
                    drop(voice);
                    let (action, reason) = ("voice.record.start", error.to_string());
                    shared.emit(ConsoleEvent::Failed { pc, action, reason });
                }
            }
            shared.emit(ConsoleEvent::VoiceChanged);
        });
        self.shared.emit(ConsoleEvent::VoiceChanged);
    }

    /// Who hears the teacher right now, if the microphone is on or a call is ringing.
    pub fn voice(&self) -> Option<Voice> {
        let voice = lock(&self.shared.voice);
        let line = voice.as_ref()?;
        let listeners = lock(&line.crowd);
        let listeners = listeners.iter().map(|(pc, it)| (*pc, it.hears.clone())).collect();
        Some(Voice {
            listeners,
            is_muted: line.mouth.as_ref().is_some_and(Mouth::is_muted),
            problem: line.problem.clone(),
            call: line.talk.as_ref().map(|talk| Call {
                pc: talk.pc,
                stage: talk.stage.clone(),
                silent_because: talk.silent_because.clone(),
                unheard_because: talk.unheard_because.clone(),
                recording: talk.is_recorded.then(|| {
                    let tape = lock(&talk.reel).tape.as_ref().map(VoiceTape::tape);
                    let tape = tape.unwrap_or_default();
                    CallRecording { since: tape.since, bytes: tape.bytes }
                }),
            }),
        })
    }

    /// The loudspeakers here, for whoever wants to listen to a recording.
    pub fn speaker(&self) -> Open<dyn Speaker> {
        Arc::clone(&self.shared.sound.speaker)
    }

    /// How loud the teacher and the student are at this moment, from 0 to 100.
    pub fn voice_levels(&self) -> (u8, u8) {
        let levels = &self.shared.levels;
        (levels.own.load(Ordering::Relaxed), levels.theirs.load(Ordering::Relaxed))
    }
}
