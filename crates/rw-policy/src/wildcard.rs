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
