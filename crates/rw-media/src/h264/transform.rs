//! One of Windows' encoders or decoders: data goes in on one side and comes out
//! on the other.

use std::mem::ManuallyDrop;

use windows::{
    Win32::{
        Media::MediaFoundation::{
            ICodecAPI, IMFMediaBuffer, IMFMediaType, IMFSample, IMFTransform,
            MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_MT_MAJOR_TYPE,
            MF_MT_SUBTYPE, MFMediaType_Video, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
            MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER,
        },
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            Variant::VARIANT,
        },
    },
    core::{GUID, Interface, Result},
};

use super::runtime::Runtime;
use crate::MediaError;

pub struct Transform {
    runtime: &'static Runtime,
    transform: IMFTransform,
    settings: ICodecAPI,
    /// Where the output goes, made to measure for the current format.
    output: Option<(IMFSample, IMFMediaBuffer)>,
}

// SAFETY: Windows registers these transforms for use from any thread, and requires
// only that calls don't overlap. Nothing here can be called through a shared
// reference, so they don't.
unsafe impl Send for Transform {}

pub enum Output {
    Data(Vec<u8>),
    /// Everything that went in has come out.
    Empty,
    /// The output has a new format, which has to be accepted first.
    NewFormat,
}

impl Transform {
    pub fn new(class: &GUID) -> std::result::Result<Self, MediaError> {
        let runtime = Runtime::get()?;
        // SAFETY: the runtime has set up COM, and the class is an MFT.
        let transform: Result<IMFTransform> =
            unsafe { CoCreateInstance(class, None, CLSCTX_INPROC_SERVER) };
        let create = |transform: IMFTransform| {
            let settings = transform.cast()?;
            Ok(Self { runtime, transform, settings, output: None })
        };
        transform.and_then(create).map_err(|error: windows::core::Error| {
            tracing::info!(%error, "Windows' H.264 codec isn't available");
            MediaError::H264Unavailable
        })
    }

    pub fn set(&mut self, setting: &GUID, value: impl Into<VARIANT>) -> Result<()> {
        // SAFETY: both pointers are valid during the call.
        unsafe { self.settings.SetValue(setting, &value.into()) }
    }

    /// A video format to fill in.
    pub fn video_type(&self, subtype: &GUID) -> Result<IMFMediaType> {
        let format = self.runtime.media_type()?;
        // SAFETY: all pointers are valid during the calls.
        unsafe {
            format.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            format.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        }
        Ok(format)
    }

    pub fn set_input(&mut self, format: &IMFMediaType) -> Result<()> {
        // SAFETY: stream 0 is the only one.
        unsafe { self.transform.SetInputType(0, format, 0) }
    }

    pub fn set_output(&mut self, format: &IMFMediaType) -> Result<()> {
        self.output = None;
        // SAFETY: stream 0 is the only one.
        unsafe { self.transform.SetOutputType(0, format, 0) }
    }

    /// The output formats on offer, best first.
    pub fn outputs(&self) -> impl Iterator<Item = IMFMediaType> {
        // SAFETY: any number may be asked for. The first that doesn't exist is an
        // error.
        (0..).map_while(|index| unsafe { self.transform.GetOutputAvailableType(0, index) }.ok())
    }

    pub fn start(&mut self) -> Result<()> {
        // SAFETY: neither message has an argument.
        unsafe {
            self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
        }
    }

    /// Puts in `size` bytes that `fill` writes. Times are in units of 100 ns.
    pub fn push(
        &mut self,
        size: usize,
        fill: impl FnOnce(&mut [u8]),
        time: i64,
        duration: i64,
    ) -> Result<()> {
        let size = u32::try_from(size).map_err(|_| windows::Win32::Foundation::E_OUTOFMEMORY)?;
        let (sample, buffer) = self.runtime.sample(size)?;
        fill(&mut Locked::new(&buffer)?.blank()[..size as usize]);
        // SAFETY: `size` bytes have been written, and stream 0 is the only one.
        unsafe {
            buffer.SetCurrentLength(size)?;
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(duration)?;
            self.transform.ProcessInput(0, &sample, 0)
        }
    }

    pub fn pull(&mut self) -> Result<Output> {
        let (sample, buffer) = self.output()?;
        let mut status = 0;
        let mut outputs = [MFT_OUTPUT_DATA_BUFFER {
            pSample: ManuallyDrop::new(Some(sample)),
            ..Default::default()
        }];
        // SAFETY: the buffer is as large as the transform asked for.
        let result = unsafe { self.transform.ProcessOutput(0, &mut outputs, &mut status) };
        for output in outputs {
            drop(ManuallyDrop::into_inner(output.pSample));
            drop(ManuallyDrop::into_inner(output.pEvents));
        }
        match result {
            Ok(()) => Ok(Output::Data(Locked::new(&buffer)?.written().to_vec())),
            Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(Output::Empty),
            Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => Ok(Output::NewFormat),
            Err(error) => Err(error),
        }
    }

    /// The buffer for the output, emptied.
    fn output(&mut self) -> Result<(IMFSample, IMFMediaBuffer)> {
        let output = match self.output.take() {
            Some(output) => output,
            None => {
                // SAFETY: stream 0 is the only one.
                let size = unsafe { self.transform.GetOutputStreamInfo(0)? }.cbSize;
                self.runtime.sample(size)?
            }
        };
        // SAFETY: nothing is a valid length.
        unsafe { output.1.SetCurrentLength(0)? };
        Ok(self.output.insert(output).clone())
    }
}

/// A buffer's memory, locked in place until this is dropped.
struct Locked<'a> {
    buffer: &'a IMFMediaBuffer,
    memory: *mut u8,
    capacity: usize,
    used: usize,
}

impl<'a> Locked<'a> {
    fn new(buffer: &'a IMFMediaBuffer) -> Result<Self> {
        let mut memory = std::ptr::null_mut();
        let (mut capacity, mut used) = (0, 0);
        // SAFETY: all pointers are valid during the call.
        unsafe { buffer.Lock(&mut memory, Some(&mut capacity), Some(&mut used))? };
        Ok(Self { buffer, memory, capacity: capacity as usize, used: used as usize })
    }

    fn written(&self) -> &[u8] {
        // SAFETY: Windows wrote this many bytes, and they stay locked while `self`
        // exists.
        unsafe { std::slice::from_raw_parts(self.memory, self.used) }
    }

    /// All of the memory, with zeros in it.
    fn blank(&mut self) -> &mut [u8] {
        // SAFETY: this many bytes are writable while `self` exists. Clearing them
        // comes first, because Windows doesn't promise that new ones are.
        unsafe {
            self.memory.write_bytes(0, self.capacity);
            std::slice::from_raw_parts_mut(self.memory, self.capacity)
        }
    }
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        // SAFETY: `new` locked the buffer.
        _ = unsafe { self.buffer.Unlock() };
    }
}
