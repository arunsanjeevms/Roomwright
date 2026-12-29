//! How recordings are made, as the dialog shows it, and back.

use std::path::{Path, PathBuf};

use rw_console::{RecordWhen, RecordWhom, RecordingFormat, RecordingSettings, RecordingSize};
use rw_policy::schedule::WeeklySchedule;
use rw_proto::PublicKey;
use rw_record::SHORTEST_PASSWORD;

use crate::{
    times::{self, TypedTime},
    ui::RecordForm,
};

/// In the order of the dialog.
const FORMATS: [RecordingFormat; 3] =
    [RecordingFormat::Mp4, RecordingFormat::Mkv, RecordingFormat::Pictures];
const WHEN: [RecordWhen; 3] = [RecordWhen::ByHand, RecordWhen::Times, RecordWhen::Always];
/// Milliseconds from one picture to the next.
const PACES: [(u32, &str); 9] = [
    (200, "Five times a second"),
    (500, "Twice a second"),
    (1000, "Every second"),
    (2000, "Every 2 seconds"),
    (5000, "Every 5 seconds"),
    (10_000, "Every 10 seconds"),
    (20_000, "Every 20 seconds"),
    (30_000, "Every 30 seconds"),
    (60_000, "Every minute"),
];
const SIZES: [(RecordingSize, &str); 4] = [
    (RecordingSize::Full, "As it is on the screen"),
    (RecordingSize::Large, "1920 × 1200"),
    (RecordingSize::Medium, "1280 × 800"),
    (RecordingSize::Small, "960 × 600"),
];
/// What a file may have at least and at most, in megabytes.
const FILE_SIZES: std::ops::RangeInclusive<u32> = 10..=1_000_000;
const LONGEST_KEPT: u32 = 3650;

/// The parts of the dialog, by their place in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    When = 1,
    Files = 2,
}

/// Why this can't be saved, and which part of the dialog it's about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub tab: Tab,
    pub text: String,
}

fn problem<T>(tab: Tab, text: impl Into<String>) -> Result<T, Problem> {
    Err(Problem { tab, text: text.into() })
}

pub fn paces() -> Vec<&'static str> {
    PACES.map(|(_, name)| name).to_vec()
}

pub fn sizes() -> Vec<&'static str> {
    SIZES.map(|(_, name)| name).to_vec()
}

/// Everything in the dialog.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub form: RecordForm,
    pub times: Vec<TypedTime>,
}

impl Draft {
    /// `people` is what the dialog offers for whose screens are recorded.
    pub fn of(settings: &RecordingSettings, people: &[RecordWhom]) -> Self {
        let pace = PACES.iter().enumerate();
        let pace = pace.min_by_key(|(_, (pace, _))| pace.abs_diff(settings.interval_ms));
        let text = |number: Option<u32>, usual: u32| number.unwrap_or(usual).to_string().into();
        let folder = settings.folder.as_ref().map(|folder| folder.display().to_string());
        let form = RecordForm {
            format: place(&FORMATS, &settings.format),
            pace: pace.map_or(0, |(index, _)| index as i32),
            size: place(&SIZES.map(|(size, _)| size), &settings.size),
            quality: f32::from(settings.quality),
            all_monitors: settings.all_monitors,
            when: place(&WHEN, &settings.when),
            whom: place(people, &settings.whom),
            folder: folder.unwrap_or_default().into(),
            split: settings.split_megabytes.is_some(),
            megabytes: text(settings.split_megabytes, 500),
            expires: settings.keep_days.is_some(),
            days: text(settings.keep_days, 30),
            encrypt: settings.encrypt,
        };
        Self { form, times: times::typed(Some(&settings.times)) }
    }

    pub fn read(&self, people: &[RecordWhom]) -> Result<RecordingSettings, Problem> {
        let form = &self.form;
        let when = chosen(&WHEN, form.when).unwrap_or_default();
        let times = match when {
            RecordWhen::Times => {
                times::schedule(&self.times).map_err(|text| Problem { tab: Tab::When, text })?
            }
            // They wait for the day when they're wanted again, if they make sense.
            _ => times::schedule(&self.times).unwrap_or(WeeklySchedule::default()),
        };
        let split_megabytes = match form.split {
            false => None,
            true => match form.megabytes.trim().parse() {
                Ok(size) if FILE_SIZES.contains(&size) => Some(size),
                _ => {
                    let (least, most) = (FILE_SIZES.start(), FILE_SIZES.end());
                    let text = format!("A file can have {least} to {most} megabytes.");
                    return problem(Tab::Files, text);
                }
            },
        };
        let keep_days = match form.expires {
            false => None,
            true => match form.days.trim().parse() {
                Ok(days) if (1..=LONGEST_KEPT).contains(&days) => Some(days),
                _ => {
                    let text = format!("Recordings can be kept for 1 to {LONGEST_KEPT} days.");
                    return problem(Tab::Files, text);
                }
            },
        };
        Ok(RecordingSettings {
            folder: read_folder(&form.folder)?,
            format: chosen(&FORMATS, form.format).unwrap_or_default(),
            interval_ms: chosen(&PACES, form.pace).map_or(1000, |(pace, _)| pace),
            size: chosen(&SIZES, form.size).map(|(size, _)| size).unwrap_or_default(),
            quality: form.quality.round().clamp(1.0, 100.0) as u8,
            all_monitors: form.all_monitors,
            split_megabytes,
            keep_days,
            encrypt: form.encrypt,
            when,
            times,
            whom: chosen(people, form.whom).unwrap_or_default(),
        })
    }
}

fn read_folder(text: &str) -> Result<Option<PathBuf>, Problem> {
    let text = text.trim().trim_matches('"');
    if text.is_empty() {
        return Ok(None);
    }
    let folder = Path::new(text);
    if !folder.is_absolute() {
        let example = r"D:\Recordings or \\server\recordings";
        return problem(Tab::Files, format!("Type the whole folder, such as {example}."));
    }
    Ok(Some(folder.to_owned()))
}

/// The password that was typed for recordings, if there is a new one.
pub fn read_password<'a>(
    settings: &RecordingSettings,
    has_one: bool,
    password: &'a str,
    again: &str,
) -> Result<Option<&'a str>, Problem> {
    if !settings.encrypt || settings.format == RecordingFormat::Pictures {
        return Ok(None);
    }
    if password.is_empty() {
        return match has_one {
            true => Ok(None),
            false => problem(Tab::Files, "Type a password for your recordings."),
        };
    }
    if password.chars().count() < SHORTEST_PASSWORD {
        let text = format!("The password needs at least {SHORTEST_PASSWORD} characters.");
        return problem(Tab::Files, text);
    }
    if password != again {
        return problem(Tab::Files, "The two passwords aren't the same. Type both again.");
    }
    Ok(Some(password))
}

/// Whose screens can be recorded without anybody asking for it, and how the dialog says
/// it. `chosen` are the desks that are chosen right now.
pub fn people(
    groups: &[Vec<String>],
    chosen: &[PublicKey],
    before: &RecordWhom,
) -> Vec<(RecordWhom, String)> {
    let count = |pcs: &[PublicKey]| match pcs.len() {
        1 => "1 desk".to_owned(),
        count => format!("{count} desks"),
    };
    let mut all = vec![(RecordWhom::Everyone, "Everyone".to_owned())];
    all.extend(groups.iter().map(|group| (RecordWhom::Group(group.clone()), group.join(" / "))));
    if !chosen.is_empty() {
        let label = format!("The desks that are chosen now ({})", count(chosen));
        all.push((RecordWhom::Pcs(chosen.to_vec()), label));
    }
    if !all.iter().any(|(whom, _)| whom == before) {
        let label = match before {
            RecordWhom::Everyone => "Everyone".to_owned(),
            RecordWhom::Group(group) => format!("{} (it is empty now)", group.join(" / ")),
            RecordWhom::Pcs(pcs) => format!("The desks from before ({})", count(pcs)),
        };
        all.push((before.clone(), label));
    }
    all
}

fn place<T: PartialEq>(all: &[T], one: &T) -> i32 {
    all.iter().position(|other| other == one).unwrap_or(0) as i32
}

fn chosen<T: Clone>(all: &[T], index: i32) -> Option<T> {
    usize::try_from(index).ok().and_then(|index| all.get(index)).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVERYONE: [RecordWhom; 1] = [RecordWhom::Everyone];

    fn read(change: impl FnOnce(&mut RecordForm)) -> Result<RecordingSettings, Problem> {
        let mut draft = Draft::of(&RecordingSettings::default(), &EVERYONE);
        change(&mut draft.form);
        draft.read(&EVERYONE)
    }

    #[test]
    fn settings_survive_the_dialog() {
        let mut usual = RecordingSettings::default();
        // The dialog always has a time to begin with.
        usual.times = times::schedule(&[TypedTime::default()]).unwrap();
        assert_eq!(Draft::of(&usual, &EVERYONE).read(&EVERYONE), Ok(usual.clone()));
        let group = RecordWhom::Group(vec!["Year 8".into()]);
        let people = [RecordWhom::Everyone, group.clone()];
        let other = RecordingSettings {
            folder: Some(r"\\server\recordings".into()),
            format: RecordingFormat::Mkv,
            interval_ms: 5000,
            size: RecordingSize::Large,
            quality: 80,
            all_monitors: true,
            split_megabytes: Some(250),
            keep_days: Some(14),
            encrypt: true,
            when: RecordWhen::Times,
            whom: group,
            ..usual
        };
        assert_eq!(Draft::of(&other, &people).read(&people), Ok(other));
    }

    #[test]
    fn what_makes_no_sense_is_told_where_it_is() {
        let tab = |change: fn(&mut RecordForm)| read(change).unwrap_err().tab;
        for change in [
            |form: &mut RecordForm| form.folder = "Recordings".into(),
            |form: &mut RecordForm| (form.split, form.megabytes) = (true, "5".into()),
            |form: &mut RecordForm| (form.split, form.megabytes) = (true, "a lot".into()),
            |form: &mut RecordForm| (form.expires, form.days) = (true, "0".into()),
        ] {
            assert_eq!(tab(change), Tab::Files);
        }
        // What isn't switched on doesn't matter.
        assert!(read(|form| (form.megabytes, form.days) = ("x".into(), "".into())).is_ok());
        let mut draft = Draft::of(&RecordingSettings::default(), &EVERYONE);
        draft.times[0].from = "soon".into();
        assert!(draft.read(&EVERYONE).is_ok());
        draft.form.when = 1;
        assert_eq!(draft.read(&EVERYONE).unwrap_err().tab, Tab::When);
        let folder = read(|form| form.folder = " \"D:\\Lessons\" ".into()).unwrap().folder;
        assert_eq!(folder, Some(PathBuf::from(r"D:\Lessons")));
    }

    #[test]
    fn a_password_is_only_needed_for_encrypted_films() {
        let film = RecordingSettings { encrypt: true, ..RecordingSettings::default() };
        let open = RecordingSettings { encrypt: false, ..film.clone() };
        let pictures = RecordingSettings { format: RecordingFormat::Pictures, ..film.clone() };
        assert_eq!(read_password(&open, false, "", ""), Ok(None));
        assert_eq!(read_password(&pictures, false, "", ""), Ok(None));
        assert_eq!(read_password(&film, true, "", ""), Ok(None));
        let new = "blue whale 7";
        assert_eq!(read_password(&film, true, new, new), Ok(Some(new)));
        for (password, again) in [("", ""), ("short", "short"), (new, ""), (new, "blue whale 8")] {
            assert!(read_password(&film, false, password, again).is_err(), "{password}");
        }
    }

    #[test]
    fn whoever_is_recorded_stays_on_offer() {
        let groups = [vec!["Year 8".to_owned()], vec!["Year 8".to_owned(), "Blue".to_owned()]];
        let pcs = |count: u8| (0..count).map(|seed| PublicKey([seed; 32])).collect::<Vec<_>>();
        let names = |chosen: &[PublicKey], before: &RecordWhom| -> Vec<String> {
            people(&groups, chosen, before).into_iter().map(|(_, name)| name).collect()
        };
        assert_eq!(names(&[], &RecordWhom::Everyone), ["Everyone", "Year 8", "Year 8 / Blue"]);
        let before = RecordWhom::Pcs(pcs(1));
        assert_eq!(
            names(&pcs(3), &before)[3..],
            ["The desks that are chosen now (3 desks)", "The desks from before (1 desk)"]
        );
        assert_eq!(names(&pcs(1), &before).len(), 4, "they are the same");
        let gone = RecordWhom::Group(vec!["Year 7".into()]);
        assert_eq!(names(&[], &gone)[3], "Year 7 (it is empty now)");
    }
}
