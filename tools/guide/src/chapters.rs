//! Reads the chapters and what is in them.

use std::{collections::BTreeMap, fs, path::Path};

use pulldown_cmark::{CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use serde_json::Value;

use crate::Result;

/// The first page. Its list of links to the chapters sets their order.
const START: &str = "README.md";
pub const SHOTS: &str = "site/src/shots";

pub struct Guide {
    pub title: String,
    /// What stands before the list of chapters.
    pub start: Vec<Event<'static>>,
    pub chapters: Vec<Chapter>,
    pub pictures: BTreeMap<String, Picture>,
}

pub struct Chapter {
    pub file: String,
    pub title: String,
    pub events: Vec<Event<'static>>,
    pub sections: Vec<Section>,
}

/// A heading and everything up to the next one.
#[derive(Default)]
pub struct Section {
    pub title: String,
    pub id: String,
    pub features: Vec<String>,
    /// Names of pictures and the descriptions beside them.
    pub pictures: Vec<(String, String)>,
    /// What is in bold type: something that the program shows.
    pub labels: Vec<String>,
    pub links: Vec<String>,
    /// The first two cells of each line in a table: code, and words in bold type.
    pub rows: Vec<(String, Vec<String>)>,
}

pub struct Picture {
    pub title: String,
    pub alt: String,
    pub dark: bool,
}

impl Chapter {
    /// The name that links use for the whole chapter.
    pub fn id(&self) -> &str {
        self.file.trim_end_matches(".md")
    }
}

impl Guide {
    pub fn read(root: &Path) -> Result<Self> {
        let folder = root.join("guide");
        let (title, start) = events(&folder.join(START))?;
        let mut files = Vec::new();
        let is_list = |event: &Event| matches!(event, Event::Start(Tag::List(_)));
        for event in start.iter().skip_while(|event| !is_list(event)) {
            if let Event::Start(Tag::Link { dest_url, .. }) = event
                && dest_url.ends_with(".md")
                && !dest_url.contains('/')
                && !files.contains(&dest_url.to_string())
            {
                files.push(dest_url.to_string());
            }
        }
        for entry in fs::read_dir(&folder)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if name != START && !files.contains(&name) {
                return Err(format!("guide/{START} has no link to {name}").into());
            }
        }
        let chapters = files
            .into_iter()
            .map(|file| {
                let (title, events) =
                    events(&folder.join(&file)).map_err(|problem| format!("{file}: {problem}"))?;
                let sections = sections(&events);
                Ok(Chapter { file, title, events, sections })
            })
            .collect::<Result<_>>()?;
        Ok(Self { title, start, chapters, pictures: pictures(root)? })
    }

    pub fn sections(&self) -> impl Iterator<Item = (&Chapter, &Section)> {
        self.chapters
            .iter()
            .flat_map(|chapter| chapter.sections.iter().map(move |section| (chapter, section)))
    }
}

/// A chapter's title, and everything after it.
fn events(path: &Path) -> Result<(String, Vec<Event<'static>>)> {
    let text = fs::read_to_string(path)?.replace("\r\n", "\n");
    let mut events: Vec<_> =
        Parser::new_ext(&text, Options::ENABLE_TABLES).map(Event::into_static).collect();
    let end = events
        .iter()
        .position(|event| *event == Event::End(TagEnd::Heading(HeadingLevel::H1)))
        .ok_or("a chapter begins with a title")?;
    let title = plain(&events[..end]);
    events.drain(..=end);
    Ok((title, events))
}

fn sections(events: &[Event<'static>]) -> Vec<Section> {
    let mut sections = vec![Section::default()];
    let mut bold: Option<usize> = None;
    let mut cell = None;
    for (index, event) in events.iter().enumerate() {
        let section = sections.last_mut().expect("there is always one");
        match event {
            Event::Start(Tag::Heading { .. }) => {
                let end = events[index..]
                    .iter()
                    .position(|event| matches!(event, Event::End(TagEnd::Heading(_))))
                    .expect("a heading ends");
                let title = plain(&events[index..index + end]);
                sections.push(Section { id: anchor(&title), title, ..Section::default() });
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                let words = html.trim().trim_start_matches("<!--").trim_end_matches("-->");
                section.features.extend(words.split_whitespace().map(str::to_owned));
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                let end = events[index..]
                    .iter()
                    .position(|event| *event == Event::End(TagEnd::Image))
                    .expect("a picture ends");
                let alt = plain(&events[index..index + end]);
                section.pictures.push((name(dest_url), alt));
            }
            Event::Start(Tag::Link { dest_url, .. }) => section.links.push(dest_url.to_string()),
            Event::Start(Tag::Strong) => bold = Some(index),
            Event::End(TagEnd::Strong) => {
                let words = plain(&events[bold.take().expect("it began")..index]);
                if let Some((_, labels)) = section.rows.last_mut().filter(|_| cell.is_some()) {
                    labels.push(words.clone());
                }
                section.labels.push(words);
            }
            Event::Start(Tag::TableRow) => {
                section.rows.push((String::new(), Vec::new()));
                cell = Some(0);
            }
            Event::End(TagEnd::TableRow) => cell = None,
            Event::End(TagEnd::TableCell) => cell = cell.map(|cell| cell + 1),
            Event::Code(code) if cell == Some(0) => {
                section.rows.last_mut().expect("inside a line").0 = code.to_string();
            }
            _ => {}
        }
    }
    sections
}

/// The words without their form.
pub fn plain(events: &[Event]) -> String {
    let mut words = String::new();
    for event in events {
        match event {
            Event::Text(text) | Event::Code(text) => words.push_str(text),
            Event::SoftBreak | Event::HardBreak => words.push(' '),
            _ => {}
        }
    }
    words
}

/// The name of a picture, without its folder and its kind.
pub fn name(address: &CowStr) -> String {
    let file = address.rsplit('/').next().unwrap_or(address);
    file.trim_end_matches(".webp").into()
}

/// What GitHub makes out of a heading, so that links work there as well.
pub fn anchor(title: &str) -> String {
    title
        .to_lowercase()
        .chars()
        .filter(|letter| letter.is_alphanumeric() || matches!(letter, ' ' | '-' | '_'))
        .map(|letter| if letter == ' ' { '-' } else { letter })
        .collect()
}

fn pictures(root: &Path) -> Result<BTreeMap<String, Picture>> {
    let list = fs::read_to_string(root.join(SHOTS).join("list.json"))?;
    let list: BTreeMap<String, Vec<Value>> = serde_json::from_str(&list)?;
    let words = |entry: &Value, name: &str| -> Result<String> {
        let words = entry[name].as_str().ok_or_else(|| format!("a picture has no {name}"))?;
        Ok(words.into())
    };
    list.values()
        .flatten()
        .map(|entry| {
            let dark = entry["dark"].as_bool().unwrap_or(false);
            let picture =
                Picture { title: words(entry, "title")?, alt: words(entry, "alt")?, dark };
            Ok((words(entry, "file")?, picture))
        })
        .collect()
}
