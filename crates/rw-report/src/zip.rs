//! Packs a few files into one, the way that spreadsheets come.

use miniz_oxide::deflate::compress_to_vec;

/// How much effort goes into making it small, up to 10.
const EFFORT: u8 = 6;
const VERSION: u16 = 20;
/// Names are written in UTF-8.
const FLAGS: u16 = 1 << 11;
const DEFLATED: u16 = 8;
/// The first day that this format knows. When a report was made stands in the report.
const NO_DATE: u32 = 0x0021_0000;

#[derive(Default)]
pub(crate) struct Zip {
    bytes: Vec<u8>,
    /// What stands at the end about each file.
    index: Vec<u8>,
    count: u16,
}

impl Zip {
    pub(crate) fn add(&mut self, name: &str, content: &[u8]) {
        let packed = compress_to_vec(content, EFFORT);
        let at = self.bytes.len() as u32;
        let mut about = Vec::new();
        about.extend(FLAGS.to_le_bytes());
        about.extend(DEFLATED.to_le_bytes());
        about.extend(NO_DATE.to_le_bytes());
        about.extend(crc32fast::hash(content).to_le_bytes());
        about.extend((packed.len() as u32).to_le_bytes());
        about.extend((content.len() as u32).to_le_bytes());
        about.extend((name.len() as u16).to_le_bytes());
        // Nothing more is known about it.
        about.extend(0u16.to_le_bytes());

        self.bytes.extend(b"PK\x03\x04");
        self.bytes.extend(VERSION.to_le_bytes());
        self.bytes.extend(&about);
        self.bytes.extend(name.as_bytes());
        self.bytes.extend(packed);

        self.index.extend(b"PK\x01\x02");
        self.index.extend(VERSION.to_le_bytes());
        self.index.extend(VERSION.to_le_bytes());
        self.index.extend(&about);
        // No comment, on the first disk, with no attributes.
        self.index.extend([0; 10]);
        self.index.extend(at.to_le_bytes());
        self.index.extend(name.as_bytes());
        self.count += 1;
    }

    pub(crate) fn finish(mut self) -> Vec<u8> {
        let at = self.bytes.len() as u32;
        self.bytes.extend(&self.index);
        self.bytes.extend(b"PK\x05\x06");
        self.bytes.extend([0; 4]);
        self.bytes.extend(self.count.to_le_bytes());
        self.bytes.extend(self.count.to_le_bytes());
        self.bytes.extend((self.index.len() as u32).to_le_bytes());
        self.bytes.extend(at.to_le_bytes());
        self.bytes.extend(0u16.to_le_bytes());
        self.bytes
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use miniz_oxide::inflate::decompress_to_vec;

    use super::*;

    /// Reads it again by the list at its end, as other programs do.
    pub(crate) fn unpack(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
        let two = |at: usize| usize::from(u16::from_le_bytes(zip[at..at + 2].try_into().unwrap()));
        let four = |at: usize| u32::from_le_bytes(zip[at..at + 4].try_into().unwrap()) as usize;
        let end = zip.len() - 22;
        assert_eq!(&zip[end..end + 4], b"PK\x05\x06");
        let mut at = four(end + 16);
        let mut files = Vec::new();
        for _ in 0..two(end + 10) {
            assert_eq!(&zip[at..at + 4], b"PK\x01\x02");
            let (packed, whole, name) = (four(at + 20), four(at + 24), two(at + 28));
            let (sum, place) = (four(at + 16), four(at + 42));
            let title = String::from_utf8(zip[at + 46..at + 46 + name].to_vec()).unwrap();
            assert_eq!(&zip[place..place + 4], b"PK\x03\x04");
            // Both places say the same about it.
            assert_eq!(zip[place + 6..place + 30], zip[at + 8..at + 32]);
            let start = place + 30 + name;
            let content = decompress_to_vec(&zip[start..start + packed]).unwrap();
            assert_eq!((content.len(), crc32fast::hash(&content) as usize), (whole, sum));
            files.push((title, content));
            at += 46 + name;
        }
        assert_eq!(at, end);
        files
    }

    #[test]
    fn files_come_out_as_they_went_in() {
        let long = b"rivers and lakes ".repeat(10_000);
        let mut zip = Zip::default();
        zip.add("a.txt", b"hello");
        zip.add("folder/\u{e9}.txt", &long);
        zip.add("nothing", b"");
        let zip = zip.finish();
        assert!(zip.len() < long.len() / 20);
        let files = unpack(&zip);
        assert_eq!(files.len(), 3);
        assert_eq!(files[0], ("a.txt".into(), b"hello".to_vec()));
        assert_eq!(files[1], ("folder/\u{e9}.txt".into(), long));
        assert!(files[2].1.is_empty());
    }
}
