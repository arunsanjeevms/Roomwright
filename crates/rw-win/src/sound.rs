//! How loud this PC is, and keeping it quiet for a while.

use std::{
    collections::HashMap,
    sync::mpsc::{self, RecvTimeoutError},
    thread::{self, JoinHandle},
    time::Duration,
};

use windows::{
    Win32::{
        Foundation::ERROR_NOT_FOUND,
        Media::Audio::{
            Endpoints::IAudioEndpointVolume, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
            PlaySoundW, SND_ALIAS, SND_ASYNC, eMultimedia, eRender,
        },
        System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree},
    },
    core::{PCWSTR, w},
};

use crate::{Doing, WinError, dialogs::Com, wide};

/// Headphones may be plugged in, or a student turns the sound up.
const LISTEN_AGAIN: Duration = Duration::from_millis(500);
/// Windows rounds what it is given.
const ROUNDING: f32 = 0.005;

/// Every message is the end of a sentence about this PC.
#[derive(Debug, thiserror::Error)]
pub enum SoundError {
    #[error("there are no speakers or headphones here")]
    NoOutput,
    #[error(transparent)]
    Windows(WinError),
}

impl From<WinError> for SoundError {
    fn from(error: WinError) -> Self {
        if error.source.code() == ERROR_NOT_FOUND.to_hresult() {
            Self::NoOutput
        } else {
            Self::Windows(error)
        }
    }
}

/// Plays the sound that Windows has for something serious, without waiting for its end.
pub fn alarm() {
    // SAFETY: the name is a constant that ends in a zero.
    let played = unsafe { PlaySoundW(w!("SystemHand"), None, SND_ALIAS | SND_ASYNC) };
    if !played.as_bool() {
        tracing::warn!("the alarm can't be heard");
    }
}

/// How loud something is, from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Level {
    volume: f32,
    muted: bool,
}

impl Level {
    fn is_like(self, other: Self) -> bool {
        self.muted == other.muted && (self.volume - other.volume).abs() < ROUNDING
    }
}

/// In percent, and 0 while it is muted.
pub fn volume() -> Result<u8, SoundError> {
    let _com = Com::start()?;
    let level = Output::in_use()?.level()?;
    Ok(if level.muted { 0 } else { (level.volume * 100.0).round() as u8 })
}

/// Sets the volume once. The person at this PC can change it again.
pub fn set_volume(percent: u8) -> Result<(), SoundError> {
    let _com = Com::start()?;
    let level = Level { volume: share(percent), muted: percent == 0 };
    Ok(Output::in_use()?.set(level)?)
}

fn share(percent: u8) -> f32 {
    f32::from(percent.min(100)) / 100.0
}

/// Keeps the sound of this PC at or below a level. Once that is over, it is as the
/// person had it.
#[derive(Default)]
pub struct SoundLimit {
    keeper: Option<(mpsc::Sender<Option<u8>>, JoinHandle<()>)>,
}

impl SoundLimit {
    /// Sets the limit in percent, or lifts it. It takes effect a moment later.
    pub fn set(&mut self, loudest: Option<u8>) {
        if self.keeper.is_none() && loudest.is_some() {
            let (limits, wanted) = mpsc::channel();
            let keeper = thread::Builder::new().name("sound limit".into()).spawn(move || {
                if let Err(error) = keep(&wanted) {
                    tracing::warn!(%error, "the sound can't be limited");
                }
            });
            match keeper {
                Ok(keeper) => self.keeper = Some((limits, keeper)),
                Err(error) => tracing::warn!(%error, "the sound can't be limited"),
            }
        }
        if let Some((limits, _)) = &self.keeper {
            let _ = limits.send(loudest);
        }
    }
}

impl Drop for SoundLimit {
    /// Returns once the sound is as the person had it.
    fn drop(&mut self) {
        if let Some((limits, keeper)) = self.keeper.take() {
            drop(limits);
            let _ = keeper.join();
        }
    }
}

/// Runs until nobody can set a limit any more.
fn keep(wanted: &mpsc::Receiver<Option<u8>>) -> Result<(), WinError> {
    let _com = Com::start()?;
    let mut changes = HashMap::new();
    let mut loudest = None;
    loop {
        let news = match loudest {
            None => wanted.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(_) => wanted.recv_timeout(LISTEN_AGAIN),
        };
        match news {
            Ok(limit) => loudest = limit,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        let done = match loudest {
            Some(loudest) => tame(&mut changes, loudest),
            None => {
                undo(&mut changes);
                Ok(())
            }
        };
        if let Err(error) = done {
            // Without any speakers there is nothing to do, until there are.
            tracing::trace!(%error, "the sound can't be turned down");
        }
    }
    undo(&mut changes);
    Ok(())
}

/// What the person had chosen, and what it was turned down to.
#[derive(Clone, Copy, Debug)]
struct Change {
    chosen: Level,
    to: Level,
}

/// Turns down whatever Windows plays sound through at the moment. `changes` has an
/// entry for each pair of speakers or headphones that isn't as the person had it.
fn tame(changes: &mut HashMap<String, Change>, loudest: u8) -> Result<(), WinError> {
    let output = Output::in_use()?;
    let (id, now) = (output.id()?, output.level()?);
    let (chosen, wanted) = settle(now, changes.get(&id), loudest);
    if !now.is_like(wanted) {
        output.set(wanted)?;
    }
    // Windows may round it, or have only a few steps.
    let to = output.level()?;
    if to.is_like(chosen) {
        changes.remove(&id);
    } else {
        changes.insert(id, Change { chosen, to });
    }
    Ok(())
}

/// Gives back what was turned down, unless the person has changed it since.
fn undo(changes: &mut HashMap<String, Change>) {
    for (id, Change { chosen, to }) in changes.drain() {
        if let Ok(output) = Output::named(&id)
            && output.level().is_ok_and(|now| now.is_like(to))
        {
            let _ = output.set(chosen);
        }
    }
}

/// What the person has chosen, and what remains of it under a limit.
fn settle(now: Level, before: Option<&Change>, loudest: u8) -> (Level, Level) {
    let is_too_loud = !now.is_like(within(now, loudest));
    let chosen = match before {
        // Turning it up in vain doesn't count. It would be loud afterwards.
        Some(change) if now.is_like(change.to) || is_too_loud => change.chosen,
        _ => now,
    };
    (chosen, within(chosen, loudest))
}

/// Turned down as far as necessary. For silence it is muted, and the volume stays
/// for later.
fn within(level: Level, loudest: u8) -> Level {
    match loudest {
        0 => Level { muted: true, ..level },
        loudest => Level { volume: level.volume.min(share(loudest)), ..level },
    }
}

/// The speakers or headphones.
struct Output {
    device: IMMDevice,
    control: IAudioEndpointVolume,
}

impl Output {
    /// What Windows plays sound through at the moment.
    fn in_use() -> Result<Self, WinError> {
        // SAFETY: COM is running on this thread, as everywhere in this module.
        let device = unsafe { devices()?.GetDefaultAudioEndpoint(eRender, eMultimedia) };
        Self::new(device.doing("finding the speakers")?)
    }

    fn named(id: &str) -> Result<Self, WinError> {
        let id = wide(id);
        // SAFETY: as above, and the name ends in a zero.
        let device = unsafe { devices()?.GetDevice(PCWSTR(id.as_ptr())) };
        Self::new(device.doing("finding the speakers")?)
    }

    fn new(device: IMMDevice) -> Result<Self, WinError> {
        // SAFETY: as above.
        let control = unsafe { device.Activate(CLSCTX_ALL, None) }.doing("reading the volume")?;
        Ok(Self { device, control })
    }

    fn id(&self) -> Result<String, WinError> {
        // SAFETY: as above. The text is copied before its memory is given back.
        unsafe {
            let id = self.device.GetId().doing("finding the speakers")?;
            let text = String::from_utf16_lossy(id.as_wide());
            CoTaskMemFree(Some(id.as_ptr().cast()));
            Ok(text)
        }
    }

    fn level(&self) -> Result<Level, WinError> {
        // SAFETY: as above.
        let read = || unsafe {
            let volume = self.control.GetMasterVolumeLevelScalar()?;
            Ok(Level { volume, muted: self.control.GetMute()?.as_bool() })
        };
        read().doing("reading the volume")
    }

    fn set(&self, level: Level) -> Result<(), WinError> {
        // SAFETY: as above. The missing name only means that no program is told who
        // changed it.
        let change = || unsafe {
            self.control.SetMasterVolumeLevelScalar(level.volume, std::ptr::null())?;
            self.control.SetMute(level.muted, std::ptr::null())
        };
        change().doing("changing the volume")
    }
}

fn devices() -> Result<IMMDeviceEnumerator, WinError> {
    // SAFETY: as above.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.doing("listing the speakers")
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOUD: Level = Level { volume: 0.8, muted: false };

    /// Only looks. Nobody's sound is changed by a test.
    #[test]
    fn the_volume_can_be_read() {
        match volume() {
            Ok(percent) => assert!(percent <= 100),
            Err(error) => assert!(matches!(error, SoundError::NoOutput), "{error}"),
        }
        let _com = Com::start().unwrap();
        if let Ok(output) = Output::in_use() {
            let again = Output::named(&output.id().unwrap()).unwrap();
            assert_eq!(again.id().unwrap(), output.id().unwrap());
        }
    }

    /// Follows one pair of speakers through a lesson, as `tame` and `undo` do.
    struct Speakers {
        now: Level,
        change: Option<Change>,
    }

    impl Speakers {
        fn limit(&mut self, loudest: u8) -> Level {
            let (chosen, wanted) = settle(self.now, self.change.as_ref(), loudest);
            self.now = wanted;
            self.change = (!wanted.is_like(chosen)).then_some(Change { chosen, to: wanted });
            self.now
        }

        fn lift(&mut self) -> Level {
            if let Some(change) = self.change.take()
                && self.now.is_like(change.to)
            {
                self.now = change.chosen;
            }
            self.now
        }
    }

    const fn at(volume: f32) -> Level {
        Level { volume, muted: false }
    }

    #[test]
    fn only_what_is_too_loud_is_turned_down() {
        assert_eq!(within(LOUD, 30), at(0.3));
        assert_eq!(within(LOUD, 80), LOUD);
        assert_eq!(within(at(0.2), 30), at(0.2));
        // It would be loud as soon as the student unmutes it.
        let muted = Level { muted: true, ..LOUD };
        assert_eq!(within(muted, 30), Level { muted: true, ..at(0.3) });
        assert_eq!(within(LOUD, 0), muted);
    }

    #[test]
    fn afterwards_the_sound_is_as_the_student_had_it() {
        let mut speakers = Speakers { now: LOUD, change: None };
        assert_eq!(speakers.limit(30), at(0.3));
        assert_eq!(speakers.limit(30), at(0.3));
        // Turning it up is no use, now or later.
        speakers.now = at(1.0);
        assert_eq!(speakers.limit(30), at(0.3));
        // A teacher changes their mind.
        assert_eq!(speakers.limit(0), Level { muted: true, ..LOUD });
        assert_eq!(speakers.limit(50), at(0.5));
        assert_eq!(speakers.lift(), LOUD);
        assert_eq!(speakers.lift(), LOUD);
    }

    #[test]
    fn a_student_may_choose_less() {
        let mut speakers = Speakers { now: LOUD, change: None };
        speakers.limit(30);
        speakers.now = at(0.1);
        assert_eq!(speakers.limit(30), at(0.1));
        assert_eq!(speakers.lift(), at(0.1));
        // Someone else's sound was quiet enough all along.
        assert_eq!(speakers.limit(30), at(0.1));
        assert!(speakers.change.is_none());
    }

    /// Never set to anything here, so it doesn't even look at the speakers.
    #[test]
    fn a_limit_that_is_never_set_does_nothing() {
        let mut limit = SoundLimit::default();
        limit.set(None);
        assert!(limit.keeper.is_none());
    }
}
