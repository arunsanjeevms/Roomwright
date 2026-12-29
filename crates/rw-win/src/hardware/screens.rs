//! What a screen says about itself, in the block that the VESA standard calls EDID.

use rw_proto::{Part, PartKind};

use super::{part, tidy};

pub(super) const WAY: &str = "screen";

/// `None` if this isn't such a block.
pub(super) fn described(edid: &[u8]) -> Option<Part> {
    let edid = edid.get(..128)?;
    if edid[..8] != [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0] {
        return None;
    }
    // Three letters with five bits each, "A" being 1.
    let letters = u16::from_be_bytes([edid[8], edid[9]]);
    let letter = |shift: u16| char::from(b'@' + ((letters >> shift) & 31) as u8);
    let maker: String = [letter(10), letter(5), letter(0)].iter().collect();
    let product = u16::from_le_bytes([edid[10], edid[11]]);
    let number = u32::from_le_bytes([edid[12], edid[13], edid[14], edid[15]]);

    let text = |wanted: u8| {
        let blocks = edid[54..126].chunks_exact(18);
        let mut texts = blocks.filter(|block| block[..3] == [0, 0, 0] && block[3] == wanted);
        let text = texts.next()?[5..].split(|byte| *byte == b'\n').next()?;
        tidy(&String::from_utf8_lossy(text))
    };
    // Ten years ago some makers gave every screen the same small number.
    let number = (number > 0xFFFF).then(|| number.to_string());
    let name = match (maker_of(&maker), text(0xFC)) {
        (Some(maker), Some(name)) if !name.to_lowercase().contains(&maker.to_lowercase()) => {
            format!("{maker} {name}")
        }
        (_, Some(name)) => name,
        (Some(maker), None) => format!("{maker} screen"),
        (None, None) => format!("{maker} {product:04X}"),
    };
    let mut found = part(PartKind::Screen, WAY, &name, text(0xFF).or(number));
    found.id = format!("{}:{maker}{product:04X}", found.id);
    Some(found)
}

fn maker_of(letters: &str) -> Option<&'static str> {
    Some(match letters {
        "ACI" | "AUS" => "ASUS",
        "ACR" => "Acer",
        "AOC" => "AOC",
        "AUO" => "AU Optronics",
        "BNQ" => "BenQ",
        "BOE" => "BOE",
        "CMN" => "Innolux",
        "DEL" => "Dell",
        "ENC" => "EIZO",
        "FUS" => "Fujitsu",
        "GSM" => "LG",
        "HPN" | "HWP" => "HP",
        "IVM" => "iiyama",
        "LEN" => "Lenovo",
        "LGD" => "LG Display",
        "MSI" => "MSI",
        "NEC" => "NEC",
        "PHL" => "Philips",
        "SAM" => "Samsung",
        "SDC" => "Samsung Display",
        "SHP" => "Sharp",
        "SNY" => "Sony",
        "VSC" => "ViewSonic",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edid(name: Option<&str>, serial: Option<&str>, number: u32) -> Vec<u8> {
        let mut edid = vec![0; 128];
        edid[..8].copy_from_slice(&[0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0]);
        // "DEL"
        let letters: u16 = (4 << 10) | (5 << 5) | 12;
        edid[8..10].copy_from_slice(&letters.to_be_bytes());
        edid[10..12].copy_from_slice(&0x40F4u16.to_le_bytes());
        edid[12..16].copy_from_slice(&number.to_le_bytes());
        for (at, (kind, text)) in [(0xFC, name), (0xFF, serial)].into_iter().enumerate() {
            let Some(text) = text else { continue };
            let block = &mut edid[72 + 18 * at..][..18];
            block[3] = kind;
            block[5..].fill(b' ');
            block[5..5 + text.len()].copy_from_slice(text.as_bytes());
            block[5 + text.len()] = b'\n';
        }
        edid
    }

    #[test]
    fn a_screen_says_who_made_it() {
        let screen = described(&edid(Some("DELL P2419H"), Some("5XK2Q93"), 7)).unwrap();
        assert_eq!(
            (screen.name.as_str(), screen.serial.as_deref()),
            ("DELL P2419H", Some("5XK2Q93"))
        );
        let screen = described(&edid(None, None, 811_741_260)).unwrap();
        assert_eq!(
            (screen.name.as_str(), screen.serial.as_deref()),
            ("Dell screen", Some("811741260"))
        );
        let screen = described(&edid(Some("P2419H"), None, 1)).unwrap();
        assert_eq!((screen.name.as_str(), screen.serial), ("Dell P2419H", None));
    }

    #[test]
    fn anything_else_is_no_screen() {
        assert_eq!(described(&[]), None);
        assert_eq!(described(&[0; 128]), None);
    }
}
