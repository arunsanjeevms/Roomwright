//! Small helpers for what is written in addresses and answers.

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

/// The longest part of an answer that anyone gets to read.
const LONGEST: usize = 200;

/// Writes any text so that it can stand between two slashes of an address, or as a value
/// behind the question mark. Signatures need exactly this way of writing it.
pub(crate) fn escape(text: &str) -> String {
    use std::fmt::Write;
    let mut escaped = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                escaped.push(char::from(byte));
            }
            _ => {
                let _ = write!(escaped, "%{byte:02X}");
            }
        }
    }
    escaped
}

/// The path to a file, each part escaped by itself.
pub(crate) fn escape_path<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    parts.into_iter().map(escape).collect::<Vec<_>>().join("/")
}

/// What stands between two marks in a small XML answer. A name before the colon is left
/// out in the search, because every server picks its own.
pub(crate) fn element(xml: &str, name: &str) -> Option<String> {
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        let end = rest.find('>')?;
        let (tag, after) = (&rest[..end], &rest[end + 1..]);
        let tag = tag.split_whitespace().next().unwrap_or_default();
        if tag.rsplit(':').next() == Some(name) {
            let text = &after[..after.find('<').unwrap_or(after.len())];
            return Some(plain(text));
        }
        rest = after;
    }
    None
}

fn plain(text: &str) -> String {
    let text = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#34;", "\""), ("&apos;", "'")]
        .into_iter()
        .fold(text.trim().to_owned(), |text, (from, to)| text.replace(from, to));
    text.replace("&amp;", "&")
}

/// Words from a server, short enough for a line and without anything odd in them.
pub(crate) fn short(text: &str) -> String {
    let clean: String = text.chars().filter(|c| !c.is_control()).take(LONGEST).collect();
    clean.trim().to_owned()
}

pub(crate) fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

pub(crate) fn keyed(key: &[u8], text: &[u8]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("a key of any length will do");
    mac.update(text);
    mac.finalize().into_bytes().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_hold_any_name() {
        assert_eq!(escape("Léa 10.15.03 (2)~.mp4"), "L%C3%A9a%2010.15.03%20%282%29~.mp4");
        assert_eq!(escape("a/b+c?d&e=f%"), "a%2Fb%2Bc%3Fd%26e%3Df%25");
        assert_eq!(escape_path(["Room 12", "a/b"]), "Room%2012/a%2Fb");
    }

    #[test]
    fn answers_are_read() {
        let answer = r#"<?xml version="1.0"?><d:error xmlns:d="DAV:" xmlns:s="x">
            <s:exception>Forbidden</s:exception><s:message lang="en"> No &lt;space&gt; &amp;amp; left
            </s:message></d:error>"#;
        assert_eq!(element(answer, "message").as_deref(), Some("No <space> &amp; left"));
        assert_eq!(element(answer, "exception").as_deref(), Some("Forbidden"));
        assert_eq!(element(answer, "Code"), None);
        assert_eq!(element("<Code", "Code"), None);
        assert_eq!(element("<Code>a", "Code").as_deref(), Some("a"));
        assert_eq!(short(&format!("one\r\ntwo{}", "x".repeat(500))).len(), LONGEST);
    }
}
