//! What the colours that programs ask for look like here.

use rw_terminal::{Colour, Style};

pub type Rgb = [u8; 3];

/// What everything is written on, and what plain text looks like. A command line is
/// dark in both colour schemes, because that is what programs choose their colours for.
pub const GROUND: Rgb = [0x13, 0x18, 0x1D];
pub const INK: Rgb = [0xE3, 0xE8, 0xEC];

/// The eight basic colours and their brighter versions, for letters.
const INKS: [Rgb; 16] = [
    GROUND,
    [0xF0, 0x74, 0x6E],
    [0x62, 0xC4, 0x80],
    [0xDB, 0xAA, 0x45],
    [0x6E, 0xA8, 0xF5],
    [0xC5, 0x8D, 0xF0],
    [0x4F, 0xC0, 0xC8],
    [0xCB, 0xD3, 0xDA],
    [0x8A, 0x96, 0xA2],
    [0xFF, 0x97, 0x91],
    [0x89, 0xDF, 0xA2],
    [0xF3, 0xCB, 0x6C],
    [0x98, 0xC3, 0xFF],
    [0xDD, 0xB1, 0xFF],
    [0x83, 0xDF, 0xE5],
    [0xFF, 0xFF, 0xFF],
];
/// The basic colours behind letters. Those are usually light.
const PAPERS: [Rgb; 9] = [
    GROUND,
    [0x8F, 0x2F, 0x2B],
    [0x1F, 0x6B, 0x3A],
    [0x7A, 0x5A, 0x10],
    [0x25, 0x52, 0x8F],
    [0x6B, 0x3A, 0x8F],
    [0x14, 0x6A, 0x72],
    [0xCB, 0xD3, 0xDA],
    [0x4B, 0x56, 0x61],
];

/// How much a letter has to stand out from what it is written on.
const READABLE: f32 = 4.5;
/// Text that a program wants to be less noticeable.
const FAINT: f32 = 3.0;

/// The colour of letters, and of what is behind them unless that is the usual ground.
///
/// Programs know nothing about these colours. Letters that couldn't be read come out
/// lighter or darker, but blocks don't, because pictures are made of them.
pub fn of(style: &Style, text: &str) -> (Rgb, Option<Rgb>) {
    let ink = match style.ink {
        Colour::Usual => INK,
        // Bold text has always been brighter, too.
        Colour::Numbered(number @ 0..=7) if style.bold => INKS[usize::from(number) + 8],
        Colour::Numbered(number) => numbered(number),
        Colour::Exact(rgb) => rgb,
    };
    let paper = match style.paper {
        Colour::Usual => None,
        Colour::Numbered(number) => {
            Some(PAPERS.get(usize::from(number)).copied().unwrap_or_else(|| numbered(number)))
        }
        Colour::Exact(rgb) => Some(rgb),
    };
    let (ink, paper) = match style.swapped {
        true => (paper.unwrap_or(GROUND), Some(ink)),
        false => (ink, paper),
    };
    let ground = paper.unwrap_or(GROUND);
    if style.hidden {
        return (ground, paper);
    }
    let (ink, least) = match style.faint {
        true => (mix(ink, ground, 0.4), FAINT),
        false => (ink, READABLE),
    };
    let is_drawn = text.chars().all(|letter| matches!(letter, '\u{2580}'..='\u{259F}'));
    (if is_drawn { ink } else { readable(ink, ground, least) }, paper)
}

fn numbered(number: u8) -> Rgb {
    let part = |step: u8| if step == 0 { 0 } else { 55 + 40 * step };
    match number {
        0..=15 => INKS[usize::from(number)],
        16..=231 => {
            let place = number - 16;
            [part(place / 36), part(place / 6 % 6), part(place % 6)]
        }
        232.. => [8 + 10 * (number - 232); 3],
    }
}

fn mix(one: Rgb, other: Rgb, share: f32) -> Rgb {
    let part = |at: usize| {
        let (one, other) = (f32::from(one[at]), f32::from(other[at]));
        (one + (other - one) * share).round() as u8
    };
    [part(0), part(1), part(2)]
}

/// How much two colours differ in brightness, from 1 to 21, the way it is measured
/// for websites.
fn contrast(one: Rgb, other: Rgb) -> f32 {
    let light = |rgb: Rgb| {
        let [red, green, blue] = rgb.map(|part| {
            let part = f32::from(part) / 255.0;
            if part <= 0.04045 { part / 12.92 } else { ((part + 0.055) / 1.055).powf(2.4) }
        });
        0.2126 * red + 0.7152 * green + 0.0722 * blue + 0.05
    };
    let (one, other) = (light(one), light(other));
    one.max(other) / one.min(other)
}

/// The nearest colour that stands out enough.
fn readable(ink: Rgb, ground: Rgb, least: f32) -> Rgb {
    let (black, white) = ([0; 3], [255; 3]);
    let away = if contrast(white, ground) > contrast(black, ground) { white } else { black };
    let mut steps = (0..10).map(|step| mix(ink, away, step as f32 / 10.0));
    steps.find(|ink| contrast(*ink, ground) >= least).unwrap_or(away)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered_style(ink: u8, paper: u8) -> Style {
        let (ink, paper) = (Colour::Numbered(ink), Colour::Numbered(paper));
        Style { ink, paper, ..Style::default() }
    }

    #[test]
    fn every_text_can_be_read() {
        for ink in 0..=255 {
            for paper in 0..=255 {
                for swapped in [false, true] {
                    let style = Style { swapped, ..numbered_style(ink, paper) };
                    let (ink_colour, behind) = of(&style, "a");
                    let contrast = contrast(ink_colour, behind.unwrap_or(GROUND));
                    assert!(contrast >= READABLE - 0.1, "{ink} on {paper}: {contrast}");
                }
            }
        }
        let faint = Style { faint: true, ..Style::default() };
        let (ink, _) = of(&faint, "a");
        assert!(contrast(ink, GROUND) >= FAINT);
        assert!(contrast(ink, GROUND) < contrast(INK, GROUND));
    }

    #[test]
    fn the_basic_colours_need_no_help_on_the_usual_ground() {
        for number in 1..=15 {
            let style = Style { ink: Colour::Numbered(number), ..Style::default() };
            assert_eq!(of(&style, "a"), (INKS[usize::from(number)], None), "{number}");
        }
        let red = Style { ink: Colour::Numbered(1), bold: true, ..Style::default() };
        assert_eq!(of(&red, "a").0, INKS[9]);
        assert_eq!(of(&Style::default(), "a"), (INK, None));
    }

    #[test]
    fn the_other_colours_are_a_cube_and_greys() {
        for (number, rgb) in
            [(16, [0, 0, 0]), (196, [255, 0, 0]), (110, [135, 175, 215]), (231, [255; 3])]
        {
            assert_eq!(numbered(number), rgb);
        }
        assert_eq!((numbered(232), numbered(255)), ([8; 3], [238; 3]));
    }

    #[test]
    fn swapped_and_hidden_text_is_what_it_says() {
        let swapped = Style { swapped: true, ..Style::default() };
        assert_eq!(of(&swapped, "a"), (GROUND, Some(INK)));
        let hidden = Style { hidden: true, ..numbered_style(7, 4) };
        assert_eq!(of(&hidden, "a"), (PAPERS[4], Some(PAPERS[4])));
    }

    #[test]
    fn pictures_made_of_blocks_keep_their_colours() {
        let exact = Colour::Exact([20, 24, 30]);
        let style = Style { ink: exact, paper: exact, ..Style::default() };
        assert_eq!(of(&style, "▀▄").0, [20, 24, 30]);
        assert_ne!(of(&style, "ab").0, [20, 24, 30]);
    }
}
