//! Text files, from whatever program wrote them.

use std::{fs::File, io::Read, path::Path};

/// Whatever is longer isn't a list that somebody made for a class.
const LARGEST_LIST: u64 = 2 << 20;

pub(crate) fn read_text(path: &Path) -> Result<String, String> {
    let mut bytes = Vec::new();
    let file = File::open(path).map_err(|error| error.to_string())?;
    file.take(LARGEST_LIST + 1).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > LARGEST_LIST {
        return Err("it is too large for a list".into());
    }
    Ok(decoded(&bytes))
}

fn decoded(bytes: &[u8]) -> String {
    let wide = |bytes: &[u8], pair: fn([u8; 2]) -> u16| {
        let (pairs, _) = bytes.as_chunks::<2>();
        String::from_utf16_lossy(&pairs.iter().copied().map(pair).collect::<Vec<_>>())
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => bytes.iter().copied().map(western).collect(),
        },
    }
}

/// Excel still saves lists in the letters of an older Windows. These are the ones of
/// Western Europe and America, Windows-1252.
fn western(byte: u8) -> char {
    const OWN: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž',
        '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}',
        'ž', 'Ÿ',
    ];
    match byte {
        0x80..=0x9F => OWN[usize::from(byte - 0x80)],
        _ => char::from(byte),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_can_come_from_any_program() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("list.txt");
        let read = |bytes: &[u8]| {
            std::fs::write(&path, bytes).unwrap();
            read_text(&path)
        };
        let text = "bücher.example\r\nZoë’s œuvre";
        assert_eq!(read(text.as_bytes()).as_deref(), Ok(text));
        assert_eq!(read(&[b"\xEF\xBB\xBF", text.as_bytes()].concat()).as_deref(), Ok(text));
        assert_eq!(read(b"b\xFCcher.example\r\nZo\xEB\x92s \x9Cuvre").as_deref(), Ok(text));
        let wide = |bytes: fn(u16) -> [u8; 2]| {
            "\u{FEFF}".encode_utf16().chain(text.encode_utf16()).flat_map(bytes).collect::<Vec<_>>()
        };
        assert_eq!(read(&wide(u16::to_le_bytes)).as_deref(), Ok(text));
        assert_eq!(read(&wide(u16::to_be_bytes)).as_deref(), Ok(text));
        assert_eq!(read(b"").as_deref(), Ok(""));
        assert_eq!(read(&[0xFF, 0xFE, b'a']).as_deref(), Ok(""));
        assert!(read(&vec![b'a'; LARGEST_LIST as usize + 1]).unwrap_err().contains("too large"));
        assert!(read_text(&folder.path().join("gone.txt")).is_err());
    }
}
