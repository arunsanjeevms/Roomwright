//! The microphone and loudspeakers of this PC, through WASAPI.
//!
//! Both are opened the way calls do it. Windows then turns other sounds down and, where
//! it can, keeps the loudspeakers out of the microphone.

use std::{collections::VecDeque, ffi::c_void, time::Instant};

use windows::{
    Win32::{
        Foundation::{CloseHandle, E_ACCESSDENIED, ERROR_NOT_FOUND, HANDLE, WAIT_OBJECT_0},
        Media::Audio::{
            AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AudioCategory_Communications,
            AudioClientProperties, EDataFlow, Endpoints::IAudioEndpointVolume, IAudioCaptureClient,
            IAudioClient2, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
            WAVE_FORMAT_PCM, WAVEFORMATEX, eCapture, eCommunications, eRender,
        },
        System::{
            Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree},
            Threading::{CreateEventW, WaitForSingleObject},
        },
    },
    core::{Error, Result as WindowsResult, init_mta},
};

use super::{LOOK, Microphone, Moment, RATE, SAMPLES, SoundError, Speaker};

/// How much Windows keeps ready, in the unit it counts time in: 100 nanoseconds.
const BUFFER: i64 = 200 * 10_000;
/// What is written ahead of what can be heard. Less could be heard as crackling on a
/// busy PC, and more as a delay.
const AHEAD: usize = SAMPLES * 2;
/// A device that says nothing for this long, in milliseconds, has stopped.
const STOPPED: u32 = 2000;

impl From<Error> for SoundError {
    fn from(error: Error) -> Self {
        if error.code() == AUDCLNT_E_DEVICE_INVALIDATED {
            Self::Moved
        } else {
            Self::Windows(error)
        }
    }
}

struct Event(HANDLE);

impl Event {
    fn new() -> WindowsResult<Self> {
        // SAFETY: nothing is passed on. The event resets itself after each wait.
        unsafe { CreateEventW(None, false, false, None) }.map(Self)
    }

    fn wait(&self) -> Result<(), SoundError> {
        // SAFETY: the event is open for as long as this lives.
        let result = unsafe { WaitForSingleObject(self.0, STOPPED) };
        if result == WAIT_OBJECT_0 { Ok(()) } else { Err(SoundError::Moved) }
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: nobody else has it.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// A device that is open for sound in the one form that voices have here.
struct Stream {
    devices: IMMDeviceEnumerator,
    flow: EDataFlow,
    device: IMMDevice,
    name: Vec<u16>,
    client: IAudioClient2,
    /// Windows signals it whenever there is room, or something new to hear.
    event: Event,
}

impl Stream {
    fn open(flow: EDataFlow) -> WindowsResult<Self> {
        init_mta()?;
        // SAFETY: this is the class that has this interface.
        let devices: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        // SAFETY: these are constants made for this call.
        let device = unsafe { devices.GetDefaultAudioEndpoint(flow, eCommunications)? };
        // SAFETY: a device has this interface.
        let client: IAudioClient2 = unsafe { device.Activate(CLSCTX_ALL, None)? };
        let call = AudioClientProperties {
            cbSize: size_of::<AudioClientProperties>() as u32,
            eCategory: AudioCategory_Communications,
            ..Default::default()
        };
        // SAFETY: the properties have their size, and the client isn't in use yet.
        if let Err(error) = unsafe { client.SetClientProperties(&call) } {
            tracing::debug!(%error, "this device doesn't know about calls");
        }
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        let event = Event::new()?;
        // SAFETY: the format lives until the call returns, and the event for as long as
        // the client.
        unsafe {
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, BUFFER, 0, &format, None)?;
            client.SetEventHandle(event.0)?;
        }
        let name = name(&device)?;
        Ok(Self { devices, flow, device, name, client, event })
    }

    fn start(&self) -> WindowsResult<()> {
        // SAFETY: the client has been initialised.
        unsafe { self.client.Start() }
    }

    /// Fails when somebody has plugged in headphones, for example, so that everything is
    /// opened again there.
    fn is_still_wanted(&self) -> Result<(), SoundError> {
        // SAFETY: these are constants made for this call.
        let now = unsafe { self.devices.GetDefaultAudioEndpoint(self.flow, eCommunications) };
        if name(&now?)? == self.name { Ok(()) } else { Err(SoundError::Moved) }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: stopping a client that never started does nothing.
        let _ = unsafe { self.client.Stop() };
    }
}

/// What Windows tells this device from others by.
fn name(device: &IMMDevice) -> WindowsResult<Vec<u16>> {
    // SAFETY: Windows returns a text that ends in a zero, and whoever asks has to free it.
    unsafe {
        let id = device.GetId()?;
        let name = id.as_wide().to_vec();
        CoTaskMemFree(Some(id.0 as *const c_void));
        Ok(name)
    }
}

/// The loudspeakers or headphones that this PC uses for calls.
pub struct DefaultSpeaker {
    stream: Stream,
    volume: IAudioEndpointVolume,
    writer: IAudioRenderClient,
    /// Samples that Windows has room for.
    room: usize,
    has_started: bool,
}

impl DefaultSpeaker {
    pub fn open() -> Result<Self, SoundError> {
        let open = || {
            let stream = Stream::open(eRender)?;
            // SAFETY: a device for sound has these interfaces, and the client is ready.
            unsafe {
                let volume = stream.device.Activate(CLSCTX_ALL, None)?;
                let writer = stream.client.GetService()?;
                let room = stream.client.GetBufferSize()? as usize;
                Ok(Self { stream, volume, writer, room, has_started: false })
            }
        };
        open().map_err(|error: Error| match error {
            error if error.code() == ERROR_NOT_FOUND.to_hresult() => SoundError::NoSpeaker,
            error => error.into(),
        })
    }

    fn waiting(&self) -> WindowsResult<usize> {
        // SAFETY: the client has been initialised.
        unsafe { self.stream.client.GetCurrentPadding() }.map(|samples| samples as usize)
    }
}

impl Speaker for DefaultSpeaker {
    fn play(&mut self, moment: &Moment) -> Result<(), SoundError> {
        let ahead = AHEAD.min(self.room);
        while self.waiting()? + SAMPLES > ahead {
            if !self.has_started {
                self.stream.start()?;
                self.has_started = true;
            }
            self.stream.event.wait()?;
        }
        // SAFETY: there is room for this many samples of two bytes each, and Windows gets
        // the buffer back before anything else happens.
        unsafe {
            let to = self.writer.GetBuffer(SAMPLES as u32)?;
            to.cast::<i16>().copy_from_nonoverlapping(moment.as_ptr(), SAMPLES);
            self.writer.ReleaseBuffer(SAMPLES as u32, 0)?;
        }
        Ok(())
    }

    fn volume(&mut self) -> Result<u8, SoundError> {
        self.stream.is_still_wanted()?;
        // SAFETY: neither needs anything more than the device.
        unsafe {
            if self.volume.GetMute()?.as_bool() {
                return Ok(0);
            }
            Ok((self.volume.GetMasterVolumeLevelScalar()? * 100.0).round() as u8)
        }
    }
}

/// The microphone that this PC uses for calls. Windows shows that it is in use for as
/// long as this lives.
pub struct DefaultMicrophone {
    stream: Stream,
    reader: IAudioCaptureClient,
    heard: VecDeque<i16>,
    looked: Instant,
}

impl DefaultMicrophone {
    pub fn open() -> Result<Self, SoundError> {
        let open = || {
            let stream = Stream::open(eCapture)?;
            // SAFETY: the client is ready, and one for a microphone has this service.
            let reader = unsafe { stream.client.GetService()? };
            stream.start()?;
            Ok(Self { stream, reader, heard: VecDeque::new(), looked: Instant::now() })
        };
        open().map_err(|error: Error| match error {
            error if error.code() == ERROR_NOT_FOUND.to_hresult() => SoundError::NoMicrophone,
            error if error.code() == E_ACCESSDENIED => SoundError::NotAllowed,
            error => error.into(),
        })
    }

    /// Takes everything that Windows has for us.
    fn take(&mut self) -> WindowsResult<()> {
        // SAFETY: Windows says how many samples of two bytes there are, and gets the
        // buffer back before the next one is taken.
        unsafe {
            while self.reader.GetNextPacketSize()? > 0 {
                let (mut samples, mut count, mut flags) = (std::ptr::null_mut(), 0, 0);
                self.reader.GetBuffer(&mut samples, &mut count, &mut flags, None, None)?;
                let size = count as usize;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || samples.is_null() {
                    self.heard.extend(std::iter::repeat_n(0, size));
                } else {
                    let samples = std::slice::from_raw_parts(samples.cast::<i16>(), size);
                    self.heard.extend(samples);
                }
                self.reader.ReleaseBuffer(count)?;
            }
        }
        Ok(())
    }
}

impl Microphone for DefaultMicrophone {
    fn listen(&mut self) -> Result<Moment, SoundError> {
        if self.looked.elapsed() >= LOOK {
            self.looked = Instant::now();
            self.stream.is_still_wanted()?;
        }
        while self.heard.len() < SAMPLES {
            self.stream.event.wait()?;
            self.take()?;
        }
        let mut heard = self.heard.drain(..SAMPLES);
        Ok(std::array::from_fn(|_| heard.next().unwrap_or(0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This PC's own loudspeakers get silence for a moment. No microphone is opened.
    #[test]
    #[ignore = "uses the loudspeakers of this PC"]
    fn loudspeakers_take_silence_at_the_right_pace() {
        let mut speaker = match DefaultSpeaker::open() {
            Ok(speaker) => speaker,
            Err(error) => return eprintln!("{error}"),
        };
        assert!(speaker.volume().unwrap() <= 100);
        let began = Instant::now();
        for _ in 0..25 {
            speaker.play(&super::super::SILENCE).unwrap();
        }
        let took = began.elapsed().as_millis();
        assert!((700..1200).contains(&took), "a second of sound took {took} ms");
    }
}
