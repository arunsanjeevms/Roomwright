//! Case-insensitive matching with `*` and `?`.

use std::str::Chars;

/// Whether `pattern` matches the whole of `text`. `*` stands for any run of
/// characters, folder separators included, and `?` for exactly one.
///
/// Only the latest `*` is ever tried again, so the work never exceeds the two
/// lengths multiplied, however many wildcards there are.
pub(crate) fn matches(pattern: &str, text: &str) -> bool {
    let (mut pattern, mut text) = (pattern.chars(), text.chars());
    // What follows the latest `*`, and the text it could still take in.
    let mut retry: Option<(Chars, Chars)> = None;
    loop {
        let text_here = text.clone();
        match (pattern.next(), text.next()) {
            (Some('*'), _) => {
                text = text_here;
                retry = Some((pattern.clone(), text.clone()));
            }
            (None, None) => return true,
            (Some(want), Some(got)) if want == '?' || same_letter(want, got) => {}
            _ => {
                let Some((after_star, untaken)) = &mut retry else {
                    return false;
                };
                if untaken.next().is_none() {
                    return false;
                }
                pattern = after_star.clone();
                text = untaken.clone();
            }
        }
    }
}

/// Compares letters the way Windows compares file names.
///
/// Capitals and small letters both have to agree. Checking only one would let
/// `ſ` pass for `s`, and any student can create a folder called `C:\Windowſ`.
pub(crate) fn same_letter(a: char, b: char) -> bool {
    a == b || (a.to_lowercase().eq(b.to_lowercase()) && a.to_uppercase().eq(b.to_uppercase()))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn stars_and_question_marks() {
        assert!(matches("game.exe", "GAME.EXE"));
        assert!(matches("game*.exe", "game.exe") && matches("game*.exe", "GameLauncher.exe"));
        assert!(matches("*craft*", "Minecraft.exe") && matches("*a*b*c", "xxaxxbxxabc"));
        assert!(matches("level?.exe", "level1.exe"));
        assert!(!matches("level?.exe", "level.exe") && !matches("level?.exe", "level10.exe"));
        assert!(!matches("game*.exe", "game.exe.txt") && !matches("game", "games"));
        assert!(matches("", "") && matches("**", "") && !matches("?", "") && !matches("", "a"));
    }

    #[test]
    fn letters_beyond_ascii_ignore_case_too() {
        assert!(matches("SCHÜLER*", "schüler.exe") && matches("игра.exe", "ИГРА.exe"));
    }

    #[test]
    fn lookalike_letters_are_different() {
        assert!(!same_letter('s', 'ſ') && !same_letter('S', 'ſ'));
        assert!(!same_letter('k', '\u{212A}') && !same_letter('K', '\u{212A}'));
        assert!(!same_letter('i', 'ı') && !same_letter('I', 'İ'));
    }

    /// Takes minutes or longer if stars are tried in every combination.
    #[test]
    fn many_stars_stay_fast() {
        let pattern = "a*".repeat(2_000) + "b";
        assert!(!matches(&pattern, &"a".repeat(4_000)));
    }

    /// Slow but obviously right: tries every length for every star.
    fn by_brute_force(pattern: &[char], text: &[char]) -> bool {
        match pattern {
            [] => text.is_empty(),
            ['*', rest @ ..] => (0..=text.len()).any(|n| by_brute_force(rest, &text[n..])),
            [want, rest @ ..] => text.split_first().is_some_and(|(got, text)| {
                (*want == '?' || want.eq_ignore_ascii_case(got)) && by_brute_force(rest, text)
            }),
        }
    }

    proptest! {
        #[test]
        fn agrees_with_brute_force(pattern in r"[abB*?\\]{0,8}", text in r"[abA\\]{0,10}") {
            let chars = |s: &str| s.chars().collect::<Vec<_>>();
            prop_assert_eq!(
                matches(&pattern, &text),
                by_brute_force(&chars(&pattern), &chars(&text)),
            );
        }
    }
}
