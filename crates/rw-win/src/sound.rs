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
            eMultimedia, eRender,
        },
        System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree},
    },
    core::PCWSTR,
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

/// Keeps the sound of this PC at or below a level. Everything is as before once it
/// is let go.
#[derive(Default)]
pub struct SoundLimit {
    keeper: Option<(mpsc::Sender<u8>, JoinHandle<()>)>,
}

impl SoundLimit {
    /// Sets the limit in percent, or lifts it.
    pub fn set(&mut self, loudest: Option<u8>) {
        let Some(loudest) = loudest else { return self.lift() };
        if let Some((limits, _)) = &self.keeper
            && limits.send(loudest).is_ok()
        {
            return;
        }
        let (limits, wanted) = mpsc::channel();
        let keeper = thread::Builder::new().name("sound limit".into()).spawn(move || {
            if let Err(error) = keep(loudest, &wanted) {
                tracing::warn!(%error, "the sound can't be limited");
            }
        });
        match keeper {
            Ok(keeper) => self.keeper = Some((limits, keeper)),
            Err(error) => tracing::warn!(%error, "the sound can't be limited"),
        }
    }

    /// Returns once the sound is as it was.
    fn lift(&mut self) {
        if let Some((limits, keeper)) = self.keeper.take() {
            drop(limits);
            let _ = keeper.join();
        }
    }
}

impl Drop for SoundLimit {
    fn drop(&mut self) {
        self.lift();
    }
}

/// Runs until nobody wants a limit any more.
fn keep(mut loudest: u8, wanted: &mpsc::Receiver<u8>) -> Result<(), WinError> {
    let _com = Com::start()?;
    let mut tamed = Tamed::default();
    loop {
        // Without any speakers there is nothing to do, until there are.
        if let Ok(output) = Output::in_use()
            && let Err(error) = output.id().and_then(|id| tamed.tame(id, &output, loudest))
        {
            tracing::debug!(%error, "the sound can't be turned down");
        }
        match wanted.recv_timeout(LISTEN_AGAIN) {
            Ok(limit) => loudest = limit,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    for (id, change) in tamed.0 {
        if let Ok(output) = Output::named(&id)
            && let Ok(now) = output.level()
            && let Some(level) = change.undone(now)
        {
            let _ = output.set(level);
        }
    }
    Ok(())
}

/// What was changed, for each pair of speakers or headphones.
#[derive(Default)]
struct Tamed(HashMap<String, Change>);

impl Tamed {
    fn tame(&mut self, id: String, output: &Output, loudest: u8) -> Result<(), WinError> {
        let now = output.level()?;
        let Some(level) = allowed(now, loudest) else { return Ok(()) };
        output.set(level)?;
        // Windows may round it, or have only a few steps.
        let to = output.level()?;
        self.0.entry(id).or_insert(Change { from: now, to }).to = to;
        Ok(())
    }
}

/// What the sound was before the first change, and what it was turned down to.
#[derive(Clone, Copy, Debug)]
struct Change {
    from: Level,
    to: Level,
}

impl Change {
    /// What to go back to, unless the person has chosen something else since.
    fn undone(self, now: Level) -> Option<Level> {
        now.is_like(self.to).then_some(self.from)
    }
}

/// What to turn the sound down to, if it is louder than allowed.
fn allowed(now: Level, loudest: u8) -> Option<Level> {
    if loudest == 0 {
        // Muting leaves the volume alone, so that it is there again afterwards.
        return (!now.muted).then_some(Level { muted: true, ..now });
    }
    let most = share(loudest);
    (now.volume > most + ROUNDING).then_some(Level { volume: most, ..now })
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

    #[test]
    fn only_what_is_too_loud_is_turned_down() {
        assert_eq!(allowed(LOUD, 30), Some(Level { volume: 0.3, muted: false }));
        assert_eq!(allowed(LOUD, 80), None);
        assert_eq!(allowed(Level { volume: 0.2, muted: false }, 30), None);
        // It would be loud as soon as the student unmutes it.
        let muted = Level { volume: 0.8, muted: true };
        assert_eq!(allowed(muted, 30), Some(Level { volume: 0.3, muted: true }));
        // Silence keeps the volume for later.
        assert_eq!(allowed(LOUD, 0), Some(Level { volume: 0.8, muted: true }));
        assert_eq!(allowed(muted, 0), None);
    }

    #[test]
    fn afterwards_the_sound_is_as_before_unless_the_student_chose_otherwise() {
        let quiet = Level { volume: 0.3, muted: false };
        let change = Change { from: LOUD, to: quiet };
        assert_eq!(change.undone(Level { volume: 0.301, ..quiet }), Some(LOUD));
        assert_eq!(change.undone(Level { volume: 0.1, ..quiet }), None);
        assert_eq!(change.undone(Level { muted: true, ..quiet }), None);
    }
}
