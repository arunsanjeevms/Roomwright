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
    core::{Error, HRESULT, Interface, PCSTR, Result, init_mta, s, w},
};

use crate::MediaError;

type Function = unsafe extern "system" fn() -> isize;
type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type Create = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
type CreateSized = unsafe extern "system" fn(u32, *mut *mut c_void) -> HRESULT;

pub struct Runtime {
    create_media_type: Create,
    create_sample: Create,
    create_memory_buffer: CreateSized,
}
