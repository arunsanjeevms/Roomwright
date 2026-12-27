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
