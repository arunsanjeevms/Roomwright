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

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn one_spelling_for_each_place() {
        assert_eq!(tidy(r"C:\Windows\explorer.exe"), r"C:\Windows\explorer.exe");
        assert_eq!(tidy("C:/Windows//System32/"), r"C:\Windows\System32");
        assert_eq!(tidy(r"\\?\C:\Windows"), r"C:\Windows");
        assert_eq!(tidy(r"C:\\Games\\"), r"C:\Games");
        assert_eq!(tidy(r"\\server\share\x.exe"), r"\\server\share\x.exe");
        assert_eq!(tidy(r"\\?\UNC\server\share\x.exe"), r"\\server\share\x.exe");
        assert_eq!(tidy("game.exe"), "game.exe");
        assert_eq!(tidy(r"\\"), "");
    }

    #[test]
    fn parent_steps_are_followed_but_never_past_the_root() {
        assert_eq!(tidy(r"C:\Windows\..\Users\kid\x.exe"), r"C:\Users\kid\x.exe");
        assert_eq!(tidy(r"C:\a\.\b\..\..\c"), r"C:\c");
        assert_eq!(tidy(r"C:\..\..\Users"), r"C:\Users");
        assert_eq!(tidy(r"\\server\share\..\..\x"), r"\\server\share\x");
    }

    #[test]
    fn spaces_at_the_end_of_a_folder_name_are_kept() {
        // Windows allows `C:\Windows \`, and it is not the Windows directory.
        assert_eq!(tidy(r"C:\Windows \System32"), r"C:\Windows \System32");
        assert_eq!(below(r"C:\Windows \System32", r"C:\Windows"), None);
    }

    #[test]
    fn only_drive_and_network_paths_are_full() {
        assert!(is_full(r"C:\x") && is_full("d:") && is_full(r"\\server\share"));
        assert!(!is_full(r"C:x") && !is_full(r"\Device\HarddiskVolume3\x") && !is_full("x.exe"));
        assert!(!is_full("") && !is_full(r"é:\x"));
    }

    #[test]
    fn below_stops_at_folder_boundaries() {
        assert_eq!(below(r"c:\WINDOWS\x.exe", r"C:\Windows"), Some("x.exe"));
        assert_eq!(below(r"C:\Windows.old\x.exe", r"C:\Windows"), None);
        assert_eq!(below(r"C:\Win", r"C:\Windows"), None);
        assert_eq!(below(r"C:\Windows", r"C:\Windows"), None);
    }

    proptest! {
        #[test]
        fn tidying_never_panics_and_settles_at_once(path in r"(\\\\\?\\)?[a-zA-Z:.\\/ é]{0,30}") {
            let once = tidy(&path);
            prop_assert_eq!(tidy(&once), once);
        }
    }
}
