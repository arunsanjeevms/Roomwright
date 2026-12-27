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
}
