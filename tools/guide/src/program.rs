//! What the program shows: its words, its menus and their shortcuts.

use std::{collections::BTreeSet, fs, path::Path};

use crate::Result;

/// Where words that somebody sees come from.
const SOURCES: [&str; 7] = [
    "apps/console/src",
    "apps/setup/src",
    "apps/setup/ui",
    "apps/student/src",
    "crates/rw-console-ui/ui",
    "crates/rw-student-ui/ui",
    "crates/rw-ui/ui",
];
const MENUS: &str = "crates/rw-console-ui/ui/main.slint";

pub struct MenuItem {
    /// More than one if it changes, such as "Record" and "Stop recording".
    pub titles: Vec<String>,
    pub shortcut: Option<String>,
}

/// Everything in quotation marks. Some of it has gaps such as `{}`.
pub struct Words {
    whole: BTreeSet<String>,
    with_gaps: Vec<Vec<String>>,
}

impl Words {
    pub fn read(root: &Path) -> Result<Self> {
        let mut found = BTreeSet::new();
        for source in SOURCES {
            read_folder(&root.join(source), &mut found)?;
        }
        let (with_gaps, whole) = found.into_iter().partition(|words| words.contains('{'));
        let gaps = |words: String| {
            let mut parts = vec![String::new()];
            for (index, part) in words.split('{').enumerate() {
                let part = match part.split_once('}') {
                    Some((_, after)) if index > 0 => after,
                    _ => part,
                };
                if index == 0 { parts[0] = part.into() } else { parts.push(part.into()) }
            }
            parts
        };
        // Those with hardly any words of their own would fit everything.
        let with_gaps = BTreeSet::into_iter(with_gaps)
            .map(gaps)
            .filter(|parts| parts.iter().map(|part| part.trim().len()).sum::<usize>() > 3)
            .collect();
        Ok(Self { whole, with_gaps })
    }

    pub fn has(&self, label: &str) -> bool {
        self.whole.contains(label) || self.with_gaps.iter().any(|parts| fits(label, parts))
    }
}

/// Whether the words fit a pattern with something in each of its gaps.
fn fits(words: &str, parts: &[String]) -> bool {
    let [first, between @ .., last] = parts else { return false };
    let Some(mut rest) = words.strip_prefix(first.as_str()) else { return false };
    for part in between {
        let Some(at) = rest.find(part.as_str()) else { return false };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(last.as_str())
}

fn read_folder(folder: &Path, found: &mut BTreeSet<String>) -> Result<()> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            read_folder(&path, found)?;
        } else if path.extension().is_some_and(|kind| kind == "rs" || kind == "slint") {
            found.extend(strings(&fs::read_to_string(&path)?));
        }
    }
    Ok(())
}

/// Every text in quotation marks in a Rust or Slint file.
fn strings(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut letters = source.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '/' if letters.peek() == Some(&'/') => {
                letters.by_ref().find(|letter| *letter == '\n');
            }
            // A quotation mark as a single letter.
            '\'' if letters.peek() == Some(&'"') => {
                letters.next();
            }
            '"' => {
                let mut words = String::new();
                while let Some(letter) = letters.next() {
                    match letter {
                        '"' => break,
                        '\\' => match letters.next() {
                            Some('n') => words.push('\n'),
                            // The text goes on in the next line.
                            Some('\n') => {
                                while letters.next_if(|letter| letter.is_whitespace()).is_some() {}
                            }
                            Some(other) => words.push(other),
                            None => break,
                        },
                        other => words.push(other),
                    }
                }
                found.push(words);
            }
            _ => {}
        }
    }
    found
}

/// Everything in the menus at the top and in the menu of a desk.
pub fn menus(root: &Path) -> Result<Vec<MenuItem>> {
    let source = fs::read_to_string(root.join(MENUS))?;
    let items = source.lines().filter_map(|line| {
        let (_, item) = line.split_once("MenuItem { title:")?;
        let end = item.find("; enabled:").or_else(|| item.find("; checkable:"));
        let title = &item[..end.or_else(|| item.find("; shortcut:")).unwrap_or(item.len())];
        let title = title.split("; activated").next()?;
        let shortcut = item.split_once("@keys(").and_then(|(_, keys)| keys.split_once(");"));
        Some(MenuItem {
            titles: strings(title),
            shortcut: shortcut.map(|(keys, _)| {
                let keys = keys.replace("Control", "Ctrl").replace(['"', ' '], "");
                keys.replace("Escape", "Esc")
            }),
        })
    });
    let items: Vec<_> = items.collect();
    if items.len() < 50 {
        return Err(format!("{MENUS} looks different: only {} menu items", items.len()).into());
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_in_quotation_marks_is_found() {
        let source =
            "let a = \"one\"; // \"not this\"\nlet b = '\"'; \"two \\\"2\\\" \\\n    three\"";
        assert_eq!(strings(source), ["one", "two \"2\" three"]);
    }

    #[test]
    fn only_real_labels_are_known() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let words = Words::read(&root).unwrap();
        let known = |label: &&str| words.has(label);
        let real = ["Show the desktop", "Needs you", "Add all 4", "Open the practice class"];
        assert_eq!(real.iter().filter(|label| !known(label)).count(), 0);
        let wrong = ["Show the dektop", "Show desktop", "Needs", "Add everything", "Save as PDF…"];
        let found: Vec<_> = wrong.into_iter().filter(known).collect();
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn gaps_take_any_words() {
        let parts = ["Eyes up for ".to_owned(), String::new()];
        assert!(fits("Eyes up for Amira Khan", &parts));
        assert!(!fits("Eyes down for Amira Khan", &parts));
        let parts = ["Wake ".to_owned(), " PCs".to_owned()];
        assert!(fits("Wake 2 PCs", &parts));
        assert!(!fits("Wake 2 cats", &parts));
    }
}
