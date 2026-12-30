//! Looks for whatever in the guide doesn't fit the program.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use crate::{
    Result,
    chapters::{Guide, SHOTS},
    program::{self, Words},
};

/// The chapter with all shortcuts.
const KEYS: &str = "keys.md";
/// Where the website leads to chapters.
const WEBSITE: &str = "site/src";
/// What stands between the names of a menu and its item.
pub const THEN: &str = " → ";

pub fn problems(root: &Path, guide: &Guide) -> Result<Vec<String>> {
    let mut problems = Vec::new();
    let features = features(root)?;

    // Where every link may lead to.
    let mut places = BTreeSet::new();
    let ids = guide.chapters.iter().map(|chapter| chapter.id());
    for id in ids.chain(guide.sections().map(|(_, section)| section.id.as_str())) {
        if !id.is_empty() && !places.insert(id) {
            problems.push(format!("two headings are called “{id}”"));
        }
    }

    let words = Words::read(root)?;
    let mut explained = BTreeSet::new();
    let mut shown = BTreeSet::new();
    let mut named = BTreeSet::new();
    let mut rows = BTreeMap::new();
    for (chapter, section) in guide.sections() {
        let at = format!("{}, “{}”", chapter.file, section.title);
        for feature in &section.features {
            if !features.contains_key(feature) {
                problems.push(format!("{at}: there is no feature {feature}"));
            }
            explained.insert(feature.as_str());
        }
        if !section.features.is_empty() && section.pictures.is_empty() {
            problems.push(format!("{at}: there is no picture"));
        }
        for (name, alt) in &section.pictures {
            match guide.pictures.get(name) {
                None => problems.push(format!("{at}: {SHOTS}/list.json has no picture {name}")),
                Some(picture) if picture.alt != *alt => {
                    problems.push(format!("{at}: {name} is described as “{}”", picture.alt));
                }
                Some(_) => {}
            }
            if !root.join(SHOTS).join(format!("{name}.webp")).exists() {
                problems.push(format!("{at}: the picture {name} is missing"));
            }
            shown.insert(name.as_str());
        }
        for label in &section.labels {
            for part in label.split(THEN) {
                if !words.has(part) {
                    problems.push(format!("{at}: the program never says “{part}”"));
                }
                named.insert(part);
            }
        }
        for link in &section.links {
            let there = match link.split_once('#') {
                _ if link.starts_with("https://") => true,
                Some(("", place)) => chapter.sections.iter().any(|section| section.id == place),
                Some((file, place)) => guide
                    .chapters
                    .iter()
                    .filter(|chapter| chapter.file == file)
                    .any(|chapter| chapter.sections.iter().any(|section| section.id == place)),
                None => root.join("guide").join(link).exists(),
            };
            if !there {
                problems.push(format!("{at}: {link} leads nowhere"));
            }
        }
        if chapter.file == KEYS {
            for (keys, labels) in &section.rows {
                rows.entry(keys.as_str()).or_insert_with(Vec::new).extend(labels);
            }
        }
    }

    for (file, place) in links_of_the_website(root)? {
        if !places.contains(place.as_str()) {
            problems.push(format!("{file} leads to “{place}”, which the guide doesn't have"));
        }
    }
    for (feature, state) in &features {
        if state != "Planned" && !explained.contains(feature.as_str()) {
            problems.push(format!("{feature} isn't explained anywhere"));
        }
    }
    for name in guide.pictures.keys() {
        if !shown.contains(name.as_str()) {
            problems.push(format!("the picture {name} isn't in the guide"));
        }
    }
    for item in program::menus(root)? {
        for title in &item.titles {
            // The number of PCs in it changes.
            if !title.contains('{') && !named.contains(title.as_str()) {
                problems.push(format!("the menu item “{title}” isn't explained anywhere"));
            }
        }
        if let Some(keys) = &item.shortcut {
            let labels = rows.get(keys.as_str());
            if !labels.is_some_and(|labels| item.titles.iter().all(|it| labels.contains(&it))) {
                problems.push(format!("{KEYS} has no line for {keys}, {}", item.titles.join(", ")));
            }
        }
    }
    Ok(problems)
}

pub fn summary(guide: &Guide) -> String {
    let count = |all: BTreeSet<&str>| all.len();
    let sections = || guide.sections().map(|(_, section)| section);
    format!(
        "{} chapters with {} sections explain {} features with {} pictures",
        guide.chapters.len(),
        sections().filter(|section| !section.id.is_empty()).count(),
        count(sections().flat_map(|section| &section.features).map(String::as_str).collect()),
        count(sections().flat_map(|section| &section.pictures).map(|it| it.0.as_str()).collect()),
    )
}

/// The places in the guide that the website leads to.
fn links_of_the_website(root: &Path) -> Result<Vec<(String, String)>> {
    let mut links = Vec::new();
    for entry in fs::read_dir(root.join(WEBSITE))? {
        let path = entry?.path();
        if path.extension().is_none_or(|kind| kind != "ts" && kind != "tsx") {
            continue;
        }
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let source = fs::read_to_string(&path)?;
        for before in ["guide: \"", "${GUIDE}#"] {
            let places = source.split(before).skip(1).filter_map(|rest| {
                let place = rest.split(['"', '`', '$']).next()?;
                (!place.is_empty()).then(|| (file.clone(), place.to_owned()))
            });
            links.extend(places);
        }
    }
    Ok(links)
}

/// Every feature in `FEATURE_PARITY.md`, with its state.
fn features(root: &Path) -> Result<BTreeMap<String, String>> {
    let list = fs::read_to_string(root.join("FEATURE_PARITY.md"))?;
    let features: BTreeMap<_, _> = list
        .lines()
        .filter_map(|line| {
            let mut cells = line.strip_prefix("| ")?.split(" | ");
            let id = cells.next()?;
            let (group, number) = id.split_once('-')?;
            let is_id = group.len() == 3 && number.chars().all(|digit| digit.is_ascii_digit());
            is_id.then(|| Some((id.to_owned(), cells.nth(2)?.trim().to_owned())))?
        })
        .collect();
    if features.len() < 50 {
        return Err(format!("FEATURE_PARITY.md has only {} features", features.len()).into());
    }
    Ok(features)
}
