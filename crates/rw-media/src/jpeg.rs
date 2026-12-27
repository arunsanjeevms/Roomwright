//! JPEG pictures, in both directions.

use bytes::Bytes;
use jpeg_encoder::{ChromaSubsamplingMethod, ColorType, Encoder};
use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

use crate::{Frame, MediaError, frame::byte_len};

/// Encodes a whole frame. Quality runs from 1 to 100.
pub fn encode(frame: &Frame, quality: u8) -> Result<Bytes, MediaError> {
    frame.check()?;
    encode_pixels(&frame.pixels, frame.width, frame.height, quality)
}

pub(crate) fn encode_pixels(
    pixels: &[u8],
    width: u32,
    height: u32,
    quality: u8,
) -> Result<Bytes, MediaError> {
    let side = |side| u16::try_from(side).map_err(|_| MediaError::TooLarge { width, height });
    let mut jpeg = Vec::new();
    let mut encoder = Encoder::new(&mut jpeg, quality.clamp(1, 100));
    // The default keeps one pixel's colour out of every four, which puts coloured
    // fringes around small text.
    encoder.set_chroma_subsampling_method(ChromaSubsamplingMethod::Average);
    encoder.encode(pixels, side(width)?, side(height)?, ColorType::Bgra)?;
    Ok(jpeg.into())
}

/// Decodes a picture that came over the network. One with more than `max_pixels`
/// is refused before any memory is set aside for it.
pub fn decode(bytes: &[u8], max_pixels: u32) -> Result<Frame, MediaError> {
    let picture = Picture::open(bytes, max_pixels)?;
    let (width, height) = (picture.width, picture.height);
    let mut pixels = Vec::new();
    picture.read(&mut pixels)?;
    Frame::new(width, height, pixels)
}
