/// Why the screen could not be captured.
///
/// A screen that is merely unavailable for now is not an error: sources report
/// it as `Grab::Blocked` and keep trying.
#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("there is no monitor number {0}")]
    NoSuchMonitor(u8),
    #[error("the monitors could not be listed: {0}")]
    Monitors(#[source] windows::core::Error),
}

/// Why a picture could not be converted, encoded, decoded or applied.
#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("{bytes} bytes are not a {width}x{height} picture")]
    BadFrame { width: u32, height: u32, bytes: usize },
    #[error("a {width}x{height} picture is over the limit")]
    TooLarge { width: u32, height: u32 },
    #[error("the picture could not be scaled: {0}")]
    Scale(String),
    #[error("the JPEG could not be encoded: {0}")]
    JpegEncode(#[from] jpeg_encoder::EncodingError),
    #[error("the JPEG could not be decoded: {0}")]
    JpegDecode(#[from] zune_jpeg::errors::DecodeErrors),
    #[error("this kind of JPEG is not used by Roomwright")]
    UnexpectedJpeg,
    #[error("the picture is {found:?} but should be {expected:?}")]
    WrongSize { expected: (u32, u32), found: (u32, u32) },
    #[error("a patch lies outside the picture")]
    PatchOutside,
    #[error("the patches cover more than the whole picture")]
    TooManyPatches,
    #[error("this edition of Windows has no H.264 support")]
    H264Unavailable,
    #[error("H.264 failed while {action}: {source}")]
    H264 { action: &'static str, source: windows::core::Error },
}

/// Says what was going on when Windows' H.264 codec gave an error.
pub(crate) trait During<T> {
    fn during(self, action: &'static str) -> Result<T, MediaError>;
}

impl<T> During<T> for windows::core::Result<T> {
    fn during(self, action: &'static str) -> Result<T, MediaError> {
        self.map_err(|source| MediaError::H264 { action, source })
    }
}
