//! H.264 as encoders give it, and as files keep it.
//!
//! In a stream, a start code comes before every unit. In a file, its length does, and
//! what a decoder has to know beforehand is stored once for all pictures.

/// What a decoder has to know before the first picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameters {
    sequence: Vec<u8>,
    picture: Vec<u8>,
}

const START: [u8; 4] = [0, 0, 0, 1];
const SEQUENCE: u8 = 7;
const PICTURE: u8 = 8;
/// Marks where one picture ends and the next begins. Files know that anyway.
const DELIMITER: u8 = 9;

fn kind(unit: &[u8]) -> u8 {
    unit.first().map_or(0, |byte| byte & 0x1F)
}

/// The units of a stream, without their start codes.
fn units(stream: &[u8]) -> impl Iterator<Item = &[u8]> {
    let starts = stream.windows(3).enumerate().filter(|(_, bytes)| *bytes == [0, 0, 1]);
    let starts: Vec<usize> = starts.map(|(at, _)| at).collect();
    let ends = starts.iter().skip(1).copied().chain([stream.len()]).collect::<Vec<_>>();
    starts.into_iter().zip(ends).filter_map(move |(start, end)| {
        let mut unit = stream.get(start + 3..end)?;
        // No unit ends in a zero, so these belong to the start code that follows.
        while let [rest @ .., 0] = unit {
            unit = rest;
        }
        (!unit.is_empty()).then_some(unit)
    })
}

impl Parameters {
    /// Finds them in a piece of a stream. They come with every key frame.
    pub fn find(stream: &[u8]) -> Option<Self> {
        let first = |wanted| units(stream).find(|unit| kind(unit) == wanted).map(<[u8]>::to_vec);
        let (sequence, picture) = (first(SEQUENCE)?, first(PICTURE)?);
        let fits = |unit: &[u8]| unit.len() <= usize::from(u16::MAX);
        (sequence.len() >= 4 && fits(&sequence) && fits(&picture))
            .then_some(Self { sequence, picture })
    }

    /// The way MP4 and MKV store them.
    pub(crate) fn to_file(&self) -> Vec<u8> {
        let [_, profile, compatible, level, ..] = self.sequence[..] else { return Vec::new() };
        // A length takes four bytes, and there is one unit of either kind.
        let mut out = vec![1, profile, compatible, level, 0xFF, 0xE1];
        out.extend((self.sequence.len() as u16).to_be_bytes());
        out.extend(&self.sequence);
        out.push(1);
        out.extend((self.picture.len() as u16).to_be_bytes());
        out.extend(&self.picture);
        if matches!(profile, 100 | 110 | 122 | 144) {
            // Half the colours, and eight bits of each: nothing else comes from Windows.
            out.extend([0xFD, 0xF8, 0xF8, 0]);
        }
        out
    }

    pub(crate) fn from_file(bytes: &[u8]) -> Option<Self> {
        let &[1, _, _, _, lengths, 0xE1, ref rest @ ..] = bytes else { return None };
        if lengths & 3 != 3 {
            return None;
        }
        let unit = |bytes: &'_ [u8]| -> Option<(Vec<u8>, usize)> {
            let length = usize::from(u16::from_be_bytes([*bytes.first()?, *bytes.get(1)?]));
            Some((bytes.get(2..2 + length)?.to_vec(), 2 + length))
        };
        let (sequence, used) = unit(rest)?;
        let rest = rest.get(used..)?;
        let (picture, _) = unit(rest.strip_prefix(&[1])?)?;
        (sequence.len() >= 4).then_some(Self { sequence, picture })
    }

    /// The way a decoder reads them.
    pub(crate) fn to_stream(&self) -> Vec<u8> {
        [&START[..], &self.sequence, &START, &self.picture].concat()
    }
}

/// Turns a piece of a stream into what files hold. What belongs to all pictures is
/// left out.
pub(crate) fn to_file(stream: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(stream.len() + 8);
    for unit in units(stream).filter(|it| !matches!(kind(it), SEQUENCE | PICTURE | DELIMITER)) {
        out.extend((unit.len() as u32).to_be_bytes());
        out.extend(unit);
    }
    out
}

/// And back. `None` if a length doesn't fit.
pub(crate) fn to_stream(mut file: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(file.len() + 8);
    while !file.is_empty() {
        let (length, rest) = file.split_first_chunk::<4>()?;
        let (unit, rest) = rest.split_at_checked(u32::from_be_bytes(*length) as usize)?;
        out.extend(START);
        out.extend(unit);
        file = rest;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two start codes of either length, a delimiter, and a unit with zeros inside.
    const STREAM: &[u8] = &[
        0, 0, 0, 1, 9, 0x10, 0, 0, 0, 1, 0x67, 77, 0x40, 31, 5, 0, 0, 0, 1, 0x68, 0xEE, 0, 0, 1,
        0x65, 1, 0, 0, 3, 2, 0, 0, 0, 1, 0x65, 7,
    ];

    #[test]
    fn a_stream_becomes_a_file_and_a_stream_again() {
        let parameters = Parameters::find(STREAM).unwrap();
        assert_eq!(parameters.sequence, [0x67, 77, 0x40, 31, 5]);
        assert_eq!(parameters.picture, [0x68, 0xEE]);
        let file = to_file(STREAM);
        assert_eq!(file, [0, 0, 0, 6, 0x65, 1, 0, 0, 3, 2, 0, 0, 0, 2, 0x65, 7]);
        let stream = to_stream(&file).unwrap();
        assert_eq!(stream, [0, 0, 0, 1, 0x65, 1, 0, 0, 3, 2, 0, 0, 0, 1, 0x65, 7]);
        assert_eq!(to_file(&stream), file);
        assert!(to_stream(&file[..file.len() - 1]).is_none());
        let first = [parameters.to_stream(), stream].concat();
        assert_eq!(Parameters::find(&first), Some(parameters));
    }

    #[test]
    fn parameters_survive_a_file() {
        let parameters = Parameters::find(STREAM).unwrap();
        let bytes = parameters.to_file();
        assert_eq!(bytes[..6], [1, 77, 0x40, 31, 0xFF, 0xE1]);
        assert_eq!(Parameters::from_file(&bytes), Some(parameters));
        for length in 0..bytes.len() {
            assert_eq!(Parameters::from_file(&bytes[..length]), None, "{length}");
        }
        let better = [0, 0, 1, 0x67, 100, 0, 40, 0, 0, 1, 0x68, 1];
        assert!(Parameters::find(&better).unwrap().to_file().ends_with(&[0xFD, 0xF8, 0xF8, 0]));
    }

    #[test]
    fn a_picture_that_needs_earlier_ones_has_no_parameters() {
        assert_eq!(Parameters::find(&[0, 0, 0, 1, 0x41, 1, 2, 3]), None);
        assert_eq!(Parameters::find(&[]), None);
        assert_eq!(to_file(&[1, 2, 3]), []);
    }
}
