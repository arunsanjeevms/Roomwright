//! A teacher's voice on this PC, and conversations that the student has accepted.
//!
//! The microphone here is opened in one place only: when the student takes a call. It is
//! closed again when the call ends, whoever ends it and however.

use std::{io, sync::Arc};

use rw_media::voice::{Ear, Microphone, Mouth, Open, SoundError, Speaker};
use rw_proto::{CallId, StudentEvent, VoiceEvent, VoicePacket};

use crate::{ConsolePort, Platform, VoiceStage};

/// What connects this PC with one console by voice.
pub(crate) struct Line {
    pub(crate) call: CallId,
    pub(crate) stage: VoiceStage,
    pub(crate) is_recorded: bool,
    ear: Option<Ear>,
    /// Listens to the student for as long as it is here.
    _mouth: Option<Mouth>,
}

impl Line {
    fn new(call: CallId, stage: VoiceStage) -> Self {
        Self { call, stage, is_recorded: false, ear: None, _mouth: None }
    }

    /// Lets the teacher be heard.
    pub(crate) fn speech(
        call: CallId,
        platform: &Arc<dyn Platform>,
        port: &Arc<dyn ConsolePort>,
    ) -> io::Result<Self> {
        let ear = Some(listen(call, platform, port)?);
        Ok(Self { ear, ..Self::new(call, VoiceStage::Speech) })
    }

    /// Asks the student. Nothing is heard yet, on either side.
    pub(crate) fn ringing(call: CallId) -> Self {
        Self::new(call, VoiceStage::Ringing)
    }

    /// The student has accepted.
    pub(crate) fn accept(
        &mut self,
        platform: &Arc<dyn Platform>,
        port: &Arc<dyn ConsolePort>,
    ) -> io::Result<()> {
        let ear = listen(self.call, platform, port)?;
        let mouth = speak(self.call, platform, port)?;
        (self.ear, self._mouth) = (Some(ear), Some(mouth));
        self.stage = VoiceStage::Talking;
        Ok(())
    }

    pub(crate) fn hear(&self, packet: &VoicePacket) {
        if let Some(ear) = self.ear.as_ref().filter(|_| packet.call == self.call) {
            ear.hear(&packet.sound);
        }
    }
}

fn listen(
    call: CallId,
    platform: &Arc<dyn Platform>,
    port: &Arc<dyn ConsolePort>,
) -> io::Result<Ear> {
    let (platform, port) = (Arc::clone(platform), Arc::clone(port));
    let open: Open<dyn Speaker> = Arc::new(move || platform.open_speaker());
    let report = move |volume: Result<u8, String>| {
        port.send_event(StudentEvent::Voice(VoiceEvent::Heard { call, volume }));
    };
    Ear::start(open, report, |_| {})
}

fn speak(
    call: CallId,
    platform: &Arc<dyn Platform>,
    port: &Arc<dyn ConsolePort>,
) -> io::Result<Mouth> {
    let platform = Arc::clone(platform);
    let open: Open<dyn Microphone> = Arc::new(move || platform.open_microphone());
    let (reports, voice) = (Arc::clone(port), Arc::clone(port));
    let report = move |problem| {
        reports.send_event(StudentEvent::Voice(VoiceEvent::Microphone { call, problem }));
    };
    Mouth::start(open, report, move |_, packet| {
        voice.send_voice(VoicePacket { call, sound: packet.into() });
    })
}

/// What a PC needs for voices.
pub trait Sounds {
    fn open_speaker(&self) -> Result<Box<dyn Speaker>, SoundError>;
    /// Called only once the student has accepted a call.
    fn open_microphone(&self) -> Result<Box<dyn Microphone>, SoundError>;
}
