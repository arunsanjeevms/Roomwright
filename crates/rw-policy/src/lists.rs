//! Lists as text with one entry on each line, the way people type them, save them and
//! pass them on.

/// A list read from text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import<P, E> {
    pub patterns: Vec<P>,
    /// The lines that couldn't be read, by number, starting from 1.
    pub errors: Vec<(usize, E)>,
}

/// `parse` returns `None` for a line that has nothing to say.
pub(crate) fn read<P, E>(text: &str, parse: impl Fn(&str) -> Result<Option<P>, E>) -> Import<P, E> {
    let mut import = Import { patterns: Vec::new(), errors: Vec::new() };
    // Windows programs often save an invisible mark at the start of a file.
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    for (index, line) in text.lines().enumerate() {
        match parse(line) {
            Ok(pattern) => import.patterns.extend(pattern),
            Err(error) => import.errors.push((index + 1, error)),
        }
    }
    import
}
