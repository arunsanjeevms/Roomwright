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

/// Decodes a picture whose size is already known, reusing `pixels`.
pub(crate) fn decode_sized(
    bytes: &[u8],
    (width, height): (u32, u32),
    pixels: &mut Vec<u8>,
) -> Result<(), MediaError> {
    let picture = Picture::open(bytes, width.saturating_mul(height))?;
    let found = (picture.width, picture.height);
    if found != (width, height) {
        return Err(MediaError::WrongSize { expected: (width, height), found });
    }
    picture.read(pixels)
}

/// A JPEG whose headers have been read and accepted, but no pixels yet.
struct Picture<'a> {
    decoder: JpegDecoder<ZCursor<&'a [u8]>>,
    width: u32,
    height: u32,
}

impl<'a> Picture<'a> {
    fn open(bytes: &'a [u8], max_pixels: u32) -> Result<Self, MediaError> {
        let options = DecoderOptions::default()
            .set_strict_mode(true)
            .set_max_width(usize::from(u16::MAX))
            .set_max_height(usize::from(u16::MAX))
            .jpeg_set_max_scans(1)
            .jpeg_set_max_metadata_size(0)
            .jpeg_set_out_colorspace(ColorSpace::BGRA);
        let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
        decoder.decode_headers()?;

        let info = decoder.info().ok_or(MediaError::UnexpectedJpeg)?;
        let (width, height) = (u32::from(info.width), u32::from(info.height));
        // Only what `encode` produces is accepted, which leaves hostile input far
        // less code to reach. A height of zero is legal in a JPEG and means the
        // real one follows the pixels, too late to be checked here.
        let ours = info.sof.is_sequential_dct() && info.components == 3 && height > 0;
        if !ours {
            return Err(MediaError::UnexpectedJpeg);
        }
        if u64::from(width) * u64::from(height) > u64::from(max_pixels) {
            return Err(MediaError::TooLarge { width, height });
        }
        Ok(Self { decoder, width, height })
    }

    fn read(mut self, pixels: &mut Vec<u8>) -> Result<(), MediaError> {
        let (width, height) = (self.width, self.height);
        let bytes = byte_len(width, height).ok_or(MediaError::TooLarge { width, height })?;
        pixels.resize(bytes, 0);
        Ok(self.decoder.decode_into(pixels)?)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::{TestPattern, compare::difference};

    const PLENTY: u32 = 1 << 24;

    fn sample(width: u32, height: u32) -> Frame {
        TestPattern::new(5, width, height).frame_at(3)
    }

    #[test]
    fn pictures_survive_the_round_trip() {
        for (width, height) in [(1, 1), (7, 5), (16, 16), (17, 33), (640, 360)] {
            for quality in [40, 75, 89, 90, 100] {
                let frame = sample(width, height);
                let decoded = decode(&encode(&frame, quality).unwrap(), PLENTY).unwrap();
                assert_eq!(decoded.size(), frame.size());
                assert!(decoded.pixels.chunks_exact(4).all(|p| p[3] == 255), "alpha is opaque");
                let limit = if width < 100 { 60.0 } else { 6.0 };
                let off = difference(&frame, &decoded).unwrap().mean;
                assert!(off < limit, "{width}x{height} at {quality} is off by {off}");
            }
        }
    }

    #[test]
    fn colours_keep_their_channels() {
        for colour in [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]] {
            let frame = Frame::filled(32, 32, colour).unwrap();
            let decoded = decode(&encode(&frame, 90).unwrap(), PLENTY).unwrap();
            assert!(difference(&frame, &decoded).unwrap().mean < 2.0, "{colour:?}");
        }
    }

    #[test]
    fn lower_quality_is_smaller() {
        let frame = sample(640, 360);
        let sizes = [95, 75, 50, 20].map(|quality| encode(&frame, quality).unwrap().len());
        assert!(sizes.is_sorted_by(|a, b| a > b), "{sizes:?}");
    }

    #[test]
    fn quality_outside_the_range_is_clamped() {
        let frame = sample(64, 64);
        assert_eq!(encode(&frame, 0).unwrap(), encode(&frame, 1).unwrap());
        assert_eq!(encode(&frame, 255).unwrap(), encode(&frame, 100).unwrap());
    }

    #[test]
    fn frames_that_cannot_be_encoded_are_refused() {
        let broken = Frame { width: 9, height: 9, pixels: vec![0; 5] };
        assert!(matches!(encode(&broken, 50), Err(MediaError::BadFrame { .. })));
        let wide = Frame::filled(65_536, 1, [0; 4]).unwrap();
        assert!(matches!(encode(&wide, 50), Err(MediaError::TooLarge { .. })));
    }

    #[test]
    fn the_pixel_limit_is_exact() {
        let jpeg = encode(&sample(40, 30), 50).unwrap();
        assert!(decode(&jpeg, 1200).is_ok());
        assert!(matches!(decode(&jpeg, 1199), Err(MediaError::TooLarge { width: 40, height: 30 })));
    }

    /// Finds the frame header, where a JPEG states its size.
    fn frame_header(jpeg: &[u8]) -> usize {
        jpeg.windows(2).position(|pair| pair == [0xFF, 0xC0]).expect("a baseline JPEG")
    }

    #[test]
    fn a_claimed_size_is_refused_before_it_is_believed() {
        let mut jpeg = encode(&sample(40, 30), 50).unwrap().to_vec();
        let sof = frame_header(&jpeg);
        jpeg[sof + 5..sof + 9].copy_from_slice(&[0xFF; 4]);
        assert!(matches!(
            decode(&jpeg, PLENTY),
            Err(MediaError::TooLarge { width: 65_535, height: 65_535 })
        ));
    }

    #[test]
    fn a_height_given_after_the_pixels_is_refused() {
        let mut jpeg = encode(&sample(40, 30), 50).unwrap().to_vec();
        let sof = frame_header(&jpeg);
        jpeg[sof + 5..sof + 7].copy_from_slice(&[0, 0]);
        // The marker that supplies the missing height goes before the end marker.
        let end = jpeg.len() - 2;
        jpeg.splice(end..end, [0xFF, 0xDC, 0x00, 0x04, 0xFF, 0xFF]);
        assert!(matches!(decode(&jpeg, PLENTY), Err(MediaError::UnexpectedJpeg)));
    }

    #[test]
    fn only_our_own_kind_of_jpeg_is_accepted() {
        let frame = sample(64, 64);
        let mut progressive = Vec::new();
        let mut encoder = Encoder::new(&mut progressive, 50);
        encoder.set_progressive(true);
        encoder.encode(&frame.pixels, 64, 64, ColorType::Bgra).unwrap();
        assert!(matches!(decode(&progressive, PLENTY), Err(MediaError::UnexpectedJpeg)));

        let mut grey = Vec::new();
        Encoder::new(&mut grey, 50).encode(&[128; 64 * 64], 64, 64, ColorType::Luma).unwrap();
        assert!(matches!(decode(&grey, PLENTY), Err(MediaError::UnexpectedJpeg)));
    }

    #[test]
    fn a_picture_cut_short_is_an_error() {
        let jpeg = encode(&sample(64, 64), 50).unwrap();
        for length in 0..jpeg.len() - 2 {
            assert!(decode(&jpeg[..length], PLENTY).is_err(), "accepted {length} bytes");
        }
    }

    #[test]
    fn a_picture_of_another_size_than_agreed_is_refused() {
        let jpeg = encode(&sample(20, 10), 50).unwrap();
        let mut pixels = Vec::new();
        assert!(decode_sized(&jpeg, (20, 10), &mut pixels).is_ok());
        for size in [(10, 20), (20, 11), (200, 100)] {
            assert!(matches!(
                decode_sized(&jpeg, size, &mut pixels),
                Err(MediaError::WrongSize { found: (20, 10), .. })
            ));
        }
        assert!(decode_sized(&jpeg, (2, 2), &mut pixels).is_err());
    }

    proptest! {
        #[test]
        fn arbitrary_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
            let _ = decode(&bytes, 1 << 16);
        }

        /// Damaged pictures reach far deeper into the decoder than random bytes.
        #[test]
        fn damaged_pictures_never_panic(
            size in (1u32..80, 1u32..80),
            quality in 1u8..=100,
            damage in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..12),
            keep in any::<prop::sample::Index>(),
            cut in any::<bool>(),
        ) {
            let mut jpeg = encode(&sample(size.0, size.1), quality).unwrap().to_vec();
            for (place, value) in damage {
                let place = place.index(jpeg.len());
                jpeg[place] = value;
            }
            if cut {
                jpeg.truncate(keep.index(jpeg.len()));
            }
            if let Ok(frame) = decode(&jpeg, 1 << 16) {
                prop_assert!(frame.check().is_ok());
                prop_assert!(frame.area().pixels() <= 1 << 16);
            }
        }
    }
}
