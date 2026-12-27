//! Windows paths as text. Nothing here looks at the disk.

use crate::wildcard::same_letter;

/// Spells a path one way: backslashes, no `\\?\` in front, no doubled or
/// trailing separators, and no `.` or `..` steps.
pub(crate) fn tidy(path: &str) -> String {
    let path = path.replace('/', r"\");
    let (root, rest) = split_root(&path);
    // `..` can't climb out of a drive, or out of the share on a server.
    let fixed = if root.is_empty() { 1 } else { 2 };
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('\\') {
        match part {
            ".." if parts.len() > fixed => {
                parts.pop();
            }
            "" | "." | ".." => {}
            part => parts.push(part),
        }
    }
    if parts.is_empty() { String::new() } else { format!("{root}{}", parts.join(r"\")) }
}

/// Separates the `\\` that marks a network path from what follows it.
fn split_root(path: &str) -> (&'static str, &str) {
    const NETWORK: &str = r"\\";
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        (NETWORK, rest)
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        ("", rest)
    } else if let Some(rest) = path.strip_prefix(NETWORK) {
        (NETWORK, rest)
    } else {
        ("", path)
    }
}

/// Whether a tidy path starts at a drive or on the network. Any other kind,
/// such as `\Device\HarddiskVolume3\…`, can't be compared with one that does.
pub(crate) fn is_full(path: &str) -> bool {
    let on_a_drive = match path.as_bytes() {
        [letter, b':'] | [letter, b':', b'\\', ..] => letter.is_ascii_alphabetic(),
        _ => false,
    };
    on_a_drive || path.starts_with(r"\\")
}

/// What is left of `path` below `folder`, or `None` if it lies elsewhere.
pub(crate) fn below<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    let mut rest = path.chars();
    for want in folder.chars() {
        rest.next().filter(|got| same_letter(want, *got))?;
    }
    rest.as_str().strip_prefix('\\')
}
