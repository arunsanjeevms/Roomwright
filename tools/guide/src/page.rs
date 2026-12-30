//! Writes all chapters as one page.

use std::{collections::BTreeSet, fmt::Write, fs, path::Path};

use data_encoding::BASE64;
use pulldown_cmark::{Alignment, CodeBlockKind, CowStr, Event, HeadingLevel, Tag, TagEnd};

use crate::{
    Result,
    chapters::{Guide, SHOTS, anchor, name, plain},
    check::THEN,
};

const REPOSITORY: &str = "https://github.com/arunsanjeevms/Roomwright";
const WEBSITE: &str = "https://roomwright.arunsanjeev.dev/";
const FONTS: &str = "crates/rw-ui/ui/fonts";
const STYLE: &str = include_str!("page.css");
const SCRIPT: &str = include_str!("page.js");
/// The size of the small pictures.
const SMALL: (u32, u32) = (800, 500);

#[derive(Clone, Copy, PartialEq)]
pub enum Pictures {
    /// In the page itself, so that one file has everything.
    Inside,
    /// In files beside the page.
    Beside,
}

pub fn write(root: &Path, guide: &Guide, pictures: Pictures) -> Result<String> {
    let mut page = String::new();
    let font = |weight: u32, name: &str| -> Result<String> {
        let bytes = fs::read(root.join(FONTS).join(name))?;
        Ok(format!(
            "@font-face{{font-family:Atkinson;font-weight:{weight};font-display:swap;\
             src:url(data:font/ttf;base64,{})}}\n",
            BASE64.encode(&bytes)
        ))
    };
    let icon = fs::read(root.join("site/public/icon.svg"))?;
    write!(
        page,
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <meta name=\"color-scheme\" content=\"light dark\">\n\
         <title>{title}</title>\n\
         <meta name=\"description\" content=\"How to use every part of Roomwright, with \
         pictures.\">\n\
         <link rel=\"icon\" href=\"data:image/svg+xml;base64,{icon}\">\n\
         <style>\n{regular}{bold}{STYLE}</style>\n</head>\n<body>\n\
         <a class=\"skip\" href=\"#content\">Skip to the text</a>\n",
        title = escape(&guide.title),
        icon = BASE64.encode(&icon),
        regular = font(400, "AtkinsonHyperlegibleNext-Regular.ttf")?,
        bold = font(700, "AtkinsonHyperlegibleNext-Bold.ttf")?,
    )?;

    page.push_str("<nav id=\"contents\" aria-label=\"Contents\">\n");
    writeln!(page, "<a class=\"home\" href=\"{WEBSITE}\">Roomwright</a>\n<ol>")?;
    for chapter in &guide.chapters {
        write!(page, "<li><a href=\"#{}\">{}</a>\n<ol>", chapter.id(), escape(&chapter.title))?;
        for section in chapter.sections.iter().filter(|section| !section.id.is_empty()) {
            write!(page, "<li><a href=\"#{}\">{}</a></li>", section.id, escape(&section.title))?;
        }
        page.push_str("</ol></li>\n");
    }
    page.push_str("</ol>\n</nav>\n<main id=\"content\">\n<header>\n");

    let writer = Writer { root, guide, pictures };
    writeln!(page, "<h1>{}</h1>", escape(&guide.title))?;
    // The list of chapters is in the page already.
    let list = guide.start.iter().position(|event| matches!(event, Event::Start(Tag::List(_))));
    writer.write(&guide.start[..list.unwrap_or(guide.start.len())], &mut page)?;
    page.push_str("</header>\n");
    for chapter in &guide.chapters {
        writeln!(page, "<section class=\"chapter\" aria-labelledby=\"{}\">", chapter.id())?;
        writeln!(page, "<h2 id=\"{}\">{}</h2>", chapter.id(), escape(&chapter.title))?;
        writer.write(&chapter.events, &mut page)?;
        page.push_str("</section>\n");
    }
    write!(
        page,
        "<footer><p>Everybody in the pictures is made up. Roomwright is free and open source: \
         <a href=\"{REPOSITORY}\">the source</a>, <a href=\"{REPOSITORY}/issues\">report a \
         mistake</a>.</p></footer>\n</main>\n\
         <a class=\"up\" href=\"#contents\">Contents</a>\n\
         <script>\n{SCRIPT}</script>\n</body>\n</html>\n"
    )?;
    Ok(page)
}

/// Copies every picture that the page for the website needs.
pub fn copy_pictures(root: &Path, guide: &Guide, folder: &Path) -> Result<()> {
    let used: BTreeSet<_> =
        guide.sections().flat_map(|(_, section)| &section.pictures).map(|it| &it.0).collect();
    fs::create_dir_all(folder.join("small"))?;
    for name in used {
        let dark = guide.pictures[name].dark;
        for name in std::iter::once(name.clone()).chain(dark.then(|| format!("{name}-dark"))) {
            for file in [format!("{name}.webp"), format!("small/{name}.webp")] {
                fs::copy(root.join(SHOTS).join(&file), folder.join(&file))
                    .map_err(|problem| format!("{file}: {problem}"))?;
            }
        }
    }
    Ok(())
}

struct Writer<'a> {
    root: &'a Path,
    guide: &'a Guide,
    pictures: Pictures,
}

impl Writer<'_> {
    fn write(&self, events: &[Event], page: &mut String) -> Result<()> {
        let mut columns: Vec<Alignment> = Vec::new();
        let mut in_head = false;
        let mut index = 0;
        while index < events.len() {
            let event = &events[index];
            index += 1;
            match event {
                Event::Start(Tag::Image { dest_url, .. }) => {
                    index += events[index..]
                        .iter()
                        .position(|event| *event == Event::End(TagEnd::Image))
                        .expect("a picture ends")
                        + 1;
                    self.picture(&name(dest_url), page)?;
                }
                Event::Start(Tag::Paragraph) => {
                    let pictures = matches!(events[index], Event::Start(Tag::Image { .. }));
                    page.push_str(if pictures { "<div class=\"pictures\">\n" } else { "<p>" });
                }
                Event::End(TagEnd::Paragraph) => {
                    let pictures = events[index - 2] == Event::End(TagEnd::Image);
                    page.push_str(if pictures { "</div>\n" } else { "</p>\n" });
                }
                Event::Start(Tag::Heading { level, .. }) => {
                    let end = events[index..]
                        .iter()
                        .position(|event| matches!(event, Event::End(TagEnd::Heading(_))))
                        .expect("a heading ends");
                    let id = anchor(&plain(&events[index..index + end]));
                    write!(page, "<{} id=\"{id}\">", tag(*level))?;
                }
                Event::End(TagEnd::Heading(level)) => writeln!(page, "</{}>", tag(*level))?,
                Event::Start(Tag::Strong) => page.push_str("<b>"),
                Event::End(TagEnd::Strong) => page.push_str("</b>"),
                Event::Start(Tag::Emphasis) => page.push_str("<em>"),
                Event::End(TagEnd::Emphasis) => page.push_str("</em>"),
                Event::Start(Tag::List(None)) => page.push_str("<ul>\n"),
                Event::End(TagEnd::List(false)) => page.push_str("</ul>\n"),
                Event::Start(Tag::List(Some(_))) => page.push_str("<ol>\n"),
                Event::End(TagEnd::List(true)) => page.push_str("</ol>\n"),
                Event::Start(Tag::Item) => page.push_str("<li>"),
                Event::End(TagEnd::Item) => page.push_str("</li>\n"),
                Event::Start(Tag::BlockQuote(_)) => page.push_str("<blockquote>\n"),
                Event::End(TagEnd::BlockQuote(_)) => page.push_str("</blockquote>\n"),
                Event::Start(Tag::Table(alignments)) => {
                    columns.clone_from(alignments);
                    page.push_str("<div class=\"table\"><table>\n");
                }
                Event::End(TagEnd::Table) => page.push_str("</tbody></table></div>\n"),
                Event::Start(Tag::TableHead) => {
                    in_head = true;
                    page.push_str("<thead><tr>");
                }
                Event::End(TagEnd::TableHead) => {
                    in_head = false;
                    page.push_str("</tr></thead>\n<tbody>");
                }
                Event::Start(Tag::TableRow) => page.push_str("<tr>"),
                Event::End(TagEnd::TableRow) => page.push_str("</tr>\n"),
                Event::Start(Tag::TableCell) => {
                    page.push_str(if in_head { "<th scope=\"col\">" } else { "<td>" });
                }
                Event::End(TagEnd::TableCell) => {
                    page.push_str(if in_head { "</th>" } else { "</td>" });
                }
                Event::Start(Tag::CodeBlock(
                    CodeBlockKind::Fenced(_) | CodeBlockKind::Indented,
                )) => {
                    page.push_str("<pre><code>");
                }
                Event::End(TagEnd::CodeBlock) => page.push_str("</code></pre>\n"),
                Event::Start(Tag::Link { dest_url, .. }) => {
                    write!(page, "<a href=\"{}\">", escape(&address(dest_url)))?;
                }
                Event::End(TagEnd::Link) => page.push_str("</a>"),
                Event::Text(text) => page.push_str(&escape(text)),
                Event::Code(code) => match keys(code) {
                    Some(keys) => page.push_str(&keys),
                    None => write!(page, "<code>{}</code>", escape(code))?,
                },
                Event::SoftBreak => page.push('\n'),
                Event::HardBreak => page.push_str("<br>\n"),
                Event::Rule => page.push_str("<hr>\n"),
                // Which features a section is about is only for the checks.
                Event::Html(_)
                | Event::InlineHtml(_)
                | Event::Start(Tag::HtmlBlock)
                | Event::End(TagEnd::HtmlBlock) => {}
                other => return Err(format!("the page has no form for {other:?}").into()),
            }
        }
        Ok(())
    }

    /// The most important part of a picture. A click opens all of it.
    fn picture(&self, name: &str, page: &mut String) -> Result<()> {
        let picture = &self.guide.pictures[name];
        let small = |name: &str| -> Result<String> {
            Ok(match self.pictures {
                Pictures::Beside => format!("small/{name}.webp"),
                Pictures::Inside => {
                    let path = self.root.join(SHOTS).join(format!("small/{name}.webp"));
                    let bytes = fs::read(path)?;
                    format!("data:image/webp;base64,{}", BASE64.encode(&bytes))
                }
            })
        };
        let large = match self.pictures {
            Pictures::Beside => format!("{name}.webp"),
            Pictures::Inside => format!("{WEBSITE}guide/{name}.webp"),
        };
        let (width, height) = SMALL;
        write!(page, "<figure><a href=\"{large}\"><picture>")?;
        if picture.dark {
            let source = small(&format!("{name}-dark"))?;
            write!(page, "<source media=\"(prefers-color-scheme: dark)\" srcset=\"{source}\">")?;
        }
        writeln!(
            page,
            "<img src=\"{}\" width=\"{width}\" height=\"{height}\" loading=\"lazy\" \
             alt=\"{}\"></picture></a><figcaption>{}</figcaption></figure>",
            small(name)?,
            escape(&picture.alt),
            escape(&picture.title),
        )?;
        Ok(())
    }
}

/// Chapters have a heading of the second level here, so everything else is one lower.
fn tag(level: HeadingLevel) -> &'static str {
    match level {
        HeadingLevel::H1 => "h2",
        HeadingLevel::H2 => "h3",
        _ => "h4",
    }
}

/// Where a link leads, now that all chapters are on one page.
fn address(link: &CowStr) -> String {
    if link.starts_with("https://") {
        return link.to_string();
    }
    match link.split_once('#') {
        Some((_, place)) => format!("#{place}"),
        None => match link.strip_prefix("../") {
            Some(file) => format!("{REPOSITORY}/blob/main/{file}"),
            None => format!("#{}", link.trim_end_matches(".md")),
        },
    }
}

/// Keys to press, such as `Ctrl+Shift+M`.
fn keys(code: &str) -> Option<String> {
    const NAMES: [&str; 19] = [
        "Ctrl",
        "Shift",
        "Alt",
        "Win",
        "Esc",
        "Enter",
        "Tab",
        "Space",
        "Del",
        "Insert",
        "Home",
        "End",
        "PageUp",
        "PageDown",
        "Left",
        "Right",
        "Up",
        "Down",
        "Backspace",
    ];
    let is_name = |key: &str| {
        NAMES.contains(&key)
            || key.strip_prefix('F').is_some_and(|number| number.parse::<u8>().is_ok())
    };
    let parts: Vec<_> = code.split('+').collect();
    let (last, others) = parts.split_last()?;
    let known = match others {
        [] => is_name(last) || matches!(*last, "," | "."),
        _ => others.iter().all(|key| is_name(key)) && (is_name(last) || last.chars().count() == 1),
    };
    known.then(|| {
        let parts = parts.iter().map(|key| format!("<kbd>{}</kbd>", escape(key)));
        parts.collect::<Vec<_>>().join("+")
    })
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        // A menu and its item stay together with the arrow between them.
        .replace(THEN, "\u{a0}→ ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_told_from_commands() {
        assert_eq!(keys("Ctrl+M").as_deref(), Some("<kbd>Ctrl</kbd>+<kbd>M</kbd>"));
        assert_eq!(keys("F5").as_deref(), Some("<kbd>F5</kbd>"));
        assert_eq!(keys("Ctrl+=").as_deref(), Some("<kbd>Ctrl</kbd>+<kbd>=</kbd>"));
        assert_eq!(keys("game.exe"), None);
        assert_eq!(keys("Files"), None);
    }

    #[test]
    fn links_stay_on_the_page() {
        assert_eq!(address(&"talk.md".into()), "#talk");
        assert_eq!(address(&"talk.md#ask-a-question".into()), "#ask-a-question");
        assert_eq!(address(&"../EVENTS.md".into()), format!("{REPOSITORY}/blob/main/EVENTS.md"));
        assert_eq!(address(&"https://example.org/".into()), "https://example.org/");
    }
}
