//! Media Foundation, loaded only when it is needed.
//!
//! Some editions of Windows come without it. A program that is linked to it in the
//! usual way doesn't even start there.

use std::{ffi::c_void, sync::OnceLock};

use windows::{
    Win32::{
        Foundation::{E_NOINTERFACE, HMODULE},
        Media::MediaFoundation::{
            IMFMediaBuffer, IMFMediaType, IMFSample, MF_VERSION, MFSTARTUP_LITE,
        },
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{Error, HRESULT, Interface, PCSTR, PCWSTR, Result, init_mta, s, w},
};

use crate::MediaError;

pub(crate) type Function = unsafe extern "system" fn() -> isize;
type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type Create = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
type CreateSized = unsafe extern "system" fn(u32, *mut *mut c_void) -> HRESULT;

pub(crate) struct Runtime {
    create_media_type: Create,
    create_sample: Create,
    create_memory_buffer: CreateSized,
}

impl Runtime {
    /// Starts Media Foundation the first time. It then stays until the program
    /// ends, because stopping it while anything is still in use is an error.
    pub fn get() -> std::result::Result<&'static Self, MediaError> {
        static RUNTIME: OnceLock<Option<Runtime>> = OnceLock::new();
        let load = || {
            let log = |error: &Error| tracing::info!(%error, "Media Foundation isn't available");
            Self::load().inspect_err(log).ok()
        };
        RUNTIME.get_or_init(load).as_ref().ok_or(MediaError::H264Unavailable)
    }

    fn load() -> Result<Self> {
        init_mta()?;
        let library = open(w!("mfplat.dll"))?;
        // SAFETY: the types are those in Microsoft's documentation.
        let (startup, runtime) = unsafe {
            use std::mem::transmute;
            let startup = transmute::<Function, Startup>(find(library, s!("MFStartup"))?);
            let runtime = Self {
                create_media_type: transmute::<Function, Create>(find(
                    library,
                    s!("MFCreateMediaType"),
                )?),
                create_sample: transmute::<Function, Create>(find(library, s!("MFCreateSample"))?),
                create_memory_buffer: transmute::<Function, CreateSized>(find(
                    library,
                    s!("MFCreateMemoryBuffer"),
                )?),
            };
            (startup, runtime)
        };
        // SAFETY: these are the documented arguments. "Lite" leaves out the network.
        unsafe { startup(MF_VERSION, MFSTARTUP_LITE).ok()? };
        Ok(runtime)
    }

    pub fn media_type(&self) -> Result<IMFMediaType> {
        // SAFETY: the function returns an object of this type.
        unsafe { created(|object| (self.create_media_type)(object)) }
    }

    /// A sample with one empty buffer of `size` bytes.
    pub fn sample(&self, size: u32) -> Result<(IMFSample, IMFMediaBuffer)> {
        // SAFETY: the functions return objects of these types, and the sample keeps
        // its own reference to the buffer.
        unsafe {
            let sample: IMFSample = created(|object| (self.create_sample)(object))?;
            let buffer: IMFMediaBuffer =
                created(|object| (self.create_memory_buffer)(size, object))?;
            sample.AddBuffer(&buffer)?;
            Ok((sample, buffer))
        }
    }
}

/// Loads a part of Windows. It is never unloaded, so its functions stay valid.
pub(crate) fn open(library: PCWSTR) -> Result<HMODULE> {
    // SAFETY: the name is a constant, and only Windows' own folder is searched.
    unsafe { LoadLibraryExW(library, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
}

pub(crate) fn find(library: HMODULE, name: PCSTR) -> Result<Function> {
    // SAFETY: the library is loaded and the name is a constant.
    unsafe { GetProcAddress(library, name) }.ok_or_else(Error::from_thread)
}

/// Takes ownership of what a function creates.
///
/// # Safety
/// On success, `create` must store a new object of type `T`.
pub(crate) unsafe fn created<T: Interface>(
    create: impl FnOnce(*mut *mut c_void) -> HRESULT,
) -> Result<T> {
    let mut object = std::ptr::null_mut();
    create(&mut object).ok()?;
    if object.is_null() {
        return Err(E_NOINTERFACE.into());
    }
    // SAFETY: the caller vouches for the type, and nobody else has the reference.
    Ok(unsafe { T::from_raw(object) })
}
