//! Files that go to student PCs, and files that come from there.
//!
//! A delivery is announced, and then its files follow one after another. It belongs
//! to the console and not to the connection: after a dropout the console announces
//! it again and goes on where it was. Reading works the same way. So whatever
//! happens to files begins with one command that names them, for the log and for
//! the student.

use std::{
    fmt,
    fs::Metadata,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use bytes::Bytes;
use serde::{Deserialize, Serialize};

use crate::{Role, TransferId};

/// The most of a file that travels in one message.
pub const PART_SIZE: usize = 256 * 1024;
/// The most files that one command can name.
pub const MOST_FILES: usize = 2_000;
/// The most text that the names in one command add up to, in bytes.
pub const MOST_PATH_TEXT: usize = 512 * 1024;
/// In bytes, for a path below some folder.
pub const LONGEST_PATH: usize = 2_000;
/// In the units that Windows counts in.
const LONGEST_NAME: usize = 255;
const LONGEST_PATTERN: usize = 255;
const MOST_PATTERNS: usize = 20;

/// A folder that every user has, wherever it is on their PC.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Folder {
    Desktop,
    #[default]
    Documents,
    Downloads,
    Pictures,
    Music,
    Videos,
    /// Any other folder, as a full path. Names such as `%USERPROFILE%` are filled in
    /// on the student PC.
    Other(String),
}

/// A folder on a student PC.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Location {
    pub folder: Folder,
    /// The way from there, such as `Homework\Week 3`. Often empty.
    pub below: String,
}

impl Location {
    pub fn is_valid(&self) -> bool {
        let folder = match &self.folder {
            Folder::Other(path) => {
                !path.trim().is_empty() && path.len() <= LONGEST_PATH && !path.contains('\0')
            }
            _ => true,
        };
        folder && is_clean_path(&self.below)
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let folder = match &self.folder {
            Folder::Desktop => "Desktop",
            Folder::Documents => "Documents",
            Folder::Downloads => "Downloads",
            Folder::Pictures => "Pictures",
            Folder::Music => "Music",
            Folder::Videos => "Videos",
            Folder::Other(path) => path.trim_end_matches('\\'),
        };
        f.write_str(folder)?;
        if self.below.is_empty() { Ok(()) } else { write!(f, "\\{}", self.below) }
    }
}

/// What happens to a file that has the same name as a new one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IfThere {
    /// The new one gets a number, as in "Plan (2).docx".
    #[default]
    KeepBoth,
    /// The old one goes to the Recycle Bin.
    Replace,
    /// The old one stays, and the new one isn't sent.
    Leave,
}

/// What happens once everything has arrived.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Afterwards {
    #[default]
    Nothing,
    /// Only for a single file.
    OpenFile,
    ShowFolder,
}

/// Files that are about to be sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delivery {
    pub id: TransferId,
    pub to: Location,
    pub if_there: IfThere,
    pub then: Afterwards,
    /// The file or folder, or the first of several.
    pub name: String,
    /// How many were chosen. A folder counts as one.
    pub items: u32,
    /// How many files that makes.
    pub files: u32,
    pub bytes: u64,
}

/// Tells whether a file is still the same one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileStamp {
    pub size: u64,
    /// When it was last changed, in steps of 100 nanoseconds since 1970. Windows is
    /// exactly as precise.
    pub modified: i64,
}

impl FileStamp {
    const STEP: u128 = 100;

    pub fn time(self) -> SystemTime {
        let away = Duration::from_nanos_u128(u128::from(self.modified.unsigned_abs()) * Self::STEP);
        let time = if self.modified < 0 {
            UNIX_EPOCH.checked_sub(away)
        } else {
            UNIX_EPOCH.checked_add(away)
        };
        time.unwrap_or(UNIX_EPOCH)
    }
}

impl From<&Metadata> for FileStamp {
    fn from(facts: &Metadata) -> Self {
        let steps = |time: Duration| i64::try_from(time.as_nanos() / Self::STEP).unwrap_or(0);
        let modified = match facts.modified().map(|time| time.duration_since(UNIX_EPOCH)) {
            Ok(Ok(after)) => steps(after),
            Ok(Err(before)) => -steps(before.duration()),
            Err(_) => 0,
        };
        Self { size: facts.len(), modified }
    }
}

/// A file as it is about to be sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewFile {
    /// Where it belongs, below the folder of the delivery. Often empty.
    pub folder: String,
    pub name: String,
    pub stamp: FileStamp,
    /// Windows has noted that it came from the internet. That note goes along, so
    /// that programs treat it with the same care on the student PC.
    pub from_internet: bool,
}

impl NewFile {
    /// The way to it from the folder of the delivery.
    pub fn path(&self) -> String {
        if self.folder.is_empty() {
            return self.name.clone();
        }
        format!("{}\\{}", self.folder, self.name)
    }

    fn is_valid(&self) -> bool {
        is_clean_path(&self.folder) && is_clean_name(&self.name)
    }
}

/// What to look for on a student PC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Search {
    pub id: TransferId,
    pub at: Location,
    /// Parts of names, or patterns such as `*.docx`. A file fits if one of them does.
    /// Without any, every file does.
    pub names: Vec<String>,
    /// Looks into the folders inside as well.
    pub deep: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundFile {
    /// The way to it from the folder that was searched.
    pub path: String,
    pub stamp: FileStamp,
}

impl FoundFile {
    pub fn name(&self) -> &str {
        self.path.rsplit('\\').next().unwrap_or(&self.path)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileCommand {
    /// Announces files. None can be sent without it.
    Deliver(Delivery),
    /// Makes a folder for files of this delivery. With `fresh` it is a new one, called
    /// "Project (2)" if there is a "Project" and both should stay.
    MakeFolder { id: TransferId, path: String, fresh: bool },
    /// Sends a file that fits into one message.
    Put { id: TransferId, file: NewFile, bytes: Bytes },
    /// Starts a larger file. The answer says how much of it has arrived earlier.
    Offer { id: TransferId, file: NewFile },
    /// Goes on with the file that was offered last.
    Part { id: TransferId, offset: u64, bytes: Bytes },
    /// The offered file is complete, and this is its SHA-256 hash.
    Finish { id: TransferId, hash: [u8; 32] },
    /// Everything has been sent, or read.
    Complete(TransferId),
    /// Nothing more will be sent or read. What has arrived stays.
    Abandon(TransferId),
    /// Looks for files and answers with the first ones.
    Find(Search),
    /// Goes on looking.
    FindMore(TransferId),
    /// Announces which files will be read. None can be read without it.
    Take { id: TransferId, from: Location, files: Vec<String> },
    /// Reads on in one of these files, counted from 0.
    Read { id: TransferId, file: u32, offset: u64, stamp: FileStamp },
    /// Puts files into the Recycle Bin.
    Delete { from: Location, files: Vec<String> },
}

impl FileCommand {
    /// Running programs and deleting are for administrators, because a mistake there
    /// hits a whole class at once. It's a guard rail and not a wall: a teacher can
    /// also take the mouse and do it by hand.
    pub fn required_role(&self) -> Role {
        match self {
            Self::Deliver(delivery)
                if delivery.then == Afterwards::OpenFile && is_program(&delivery.name) =>
            {
                Role::Admin
            }
            Self::Delete { .. } => Role::Admin,
            _ => Role::Teacher,
        }
    }

    /// Whether it makes sense. A console that follows the rules never sends one that
    /// doesn't.
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Deliver(delivery) => {
                delivery.to.is_valid()
                    && is_clean_name(&delivery.name)
                    && (delivery.then != Afterwards::OpenFile || delivery.files <= 1)
            }
            Self::MakeFolder { path, .. } => !path.is_empty() && is_clean_path(path),
            Self::Put { file, bytes, .. } => {
                file.is_valid() && bytes.len() <= PART_SIZE && bytes.len() as u64 == file.stamp.size
            }
            Self::Offer { file, .. } => file.is_valid(),
            Self::Part { bytes, .. } => !bytes.is_empty() && bytes.len() <= PART_SIZE,
            Self::Find(search) => {
                search.at.is_valid()
                    && search.names.len() <= MOST_PATTERNS
                    && search.names.iter().all(|name| is_pattern(name))
            }
            Self::Take { from, files, .. } | Self::Delete { from, files } => {
                from.is_valid()
                    && (1..=MOST_FILES).contains(&files.len())
                    && files.iter().map(String::len).sum::<usize>() <= MOST_PATH_TEXT
                    && files.iter().all(|path| !path.is_empty() && is_clean_path(path))
            }
            Self::Finish { .. }
            | Self::Complete(_)
            | Self::Abandon(_)
            | Self::FindMore(_)
            | Self::Read { .. } => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileReply {
    /// So much of the file is there already. The rest is wanted.
    Ready {
        have: u64,
    },
    /// The file or folder is in its place, under this name.
    Placed(String),
    /// A file with this name was there, and it was to stay.
    Kept,
    Found {
        files: Vec<FoundFile>,
        /// Files and folders that couldn't be looked at.
        left_out: u32,
        /// There is more to look at.
        more: bool,
    },
    Bytes(Bytes),
    /// The file isn't the one that was found any more.
    Changed(FileStamp),
    Deleted {
        gone: u32,
        problems: Vec<FileProblem>,
    },
    /// These files haven't been announced, or not to this user. The console has to do
    /// it again.
    Unannounced,
    /// What arrived isn't the file that was offered. It has to be sent again.
    Damaged,
}

/// Why something didn't work with one file while others were fine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileProblem {
    pub file: String,
    pub reason: String,
}

/// Whether Windows takes this as the name of a file or folder, and as nothing else.
pub fn is_clean_name(name: &str) -> bool {
    !name.is_empty()
        && name.encode_utf16().count() <= LONGEST_NAME
        && !name.contains(is_forbidden)
        && !name.ends_with(['.', ' '])
        && !is_device(name)
}

/// Whether this leads from a folder to something inside it, and nowhere else. An
/// empty path is the folder itself.
pub fn is_clean_path(path: &str) -> bool {
    path.is_empty() || path.len() <= LONGEST_PATH && path.split('\\').all(is_clean_name)
}

fn is_forbidden(letter: char) -> bool {
    letter.is_control() || matches!(letter, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
}

/// Names that have meant devices since the days of DOS, with any ending.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    if matches!(&*stem, "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    let number = stem.strip_prefix("COM").or(stem.strip_prefix("LPT"));
    let mut number = number.unwrap_or_default().chars();
    let digit = number.next().is_some_and(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'));
    digit && number.next().is_none()
}

fn is_pattern(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= LONGEST_PATTERN
        && !text.contains(|c: char| c.is_control() || matches!(c, '/' | '\\' | ':'))
}

/// Turns any text into a name that a file can have here, whoever has chosen it. Path
/// separators don't survive, so it can't lead anywhere.
pub fn safe_name(name: &str) -> String {
    /// Leaves room for a number or a student's name.
    const LONGEST: usize = 180;
    const LONGEST_ENDING: usize = 20;
    // Letters that turn the direction of writing can make a program look like a
    // picture. They can't be seen themselves.
    let is_hidden = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}');
    let visible = name.chars().filter(|c| !is_hidden(*c));
    let mut safe: String = visible.map(|c| if is_forbidden(c) { '_' } else { c }).collect();
    if safe.chars().count() > LONGEST {
        let ending = safe.rsplit_once('.').map(|(_, ending)| format!(".{ending}"));
        let ending = ending.filter(|ending| ending.chars().count() <= LONGEST_ENDING);
        let ending = ending.unwrap_or_default();
        safe = safe.chars().take(LONGEST - ending.chars().count()).collect::<String>() + &ending;
    }
    // Letters outside of the usual ones count twice.
    while safe.encode_utf16().count() > LONGEST_NAME {
        safe.pop();
    }
    safe.truncate(safe.trim_end_matches(['.', ' ']).len());
    if safe.is_empty() || is_device(&safe) {
        safe.insert(0, '_');
    }
    safe
}

/// Whether opening it would run it, as far as its name tells.
pub fn is_program(name: &str) -> bool {
    const ENDINGS: [&str; 40] = [
        "appinstaller",
        "application",
        "appref-ms",
        "appx",
        "appxbundle",
        "bat",
        "chm",
        "cmd",
        "com",
        "cpl",
        "exe",
        "gadget",
        "hta",
        "inf",
        "jar",
        "js",
        "jse",
        "lnk",
        "msc",
        "msi",
        "msix",
        "msixbundle",
        "msp",
        "mst",
        "pif",
        "ps1",
        "ps1xml",
        "psm1",
        "py",
        "pyw",
        "reg",
        "scf",
        "scr",
        "settingcontent-ms",
        "url",
        "vb",
        "vbe",
        "vbs",
        "wsf",
        "wsh",
    ];
    let ending = name.trim_end_matches(['.', ' ']).rsplit_once('.').map(|(_, ending)| ending);
    ending.is_some_and(|ending| ENDINGS.contains(&&*ending.to_ascii_lowercase()))
}

/// A size as people read it, such as "3.4 MB".
pub fn amount(bytes: u64) -> String {
    if bytes < 1000 {
        return if bytes == 1 { "1 byte".into() } else { format!("{bytes} bytes") };
    }
    let mut size = bytes as f64 / 1024.0;
    let mut units = ["KB", "MB", "GB", "TB", "PB"].into_iter();
    let mut unit = units.next().unwrap_or_default();
    // What would be shown with four digits looks better with the next unit.
    while size >= 999.5
        && let Some(next) = units.next()
    {
        (size, unit) = (size / 1024.0, next);
    }
    if size < 9.95 { format!("{size:.1} {unit}") } else { format!("{size:.0} {unit}") }
}

/// One of several things, and how many more there are, such as "Plan.docx and 3 more".
pub fn first_of(name: &str, count: usize) -> String {
    match count {
        0 | 1 => name.to_owned(),
        count => format!("{name} and {} more", count - 1),
    }
}

/// The same with folders among them, such as "Project, 12 files".
pub fn summary(name: &str, items: usize, files: usize) -> String {
    let first = first_of(name, items);
    if files > items { format!("{first}, {files} files") } else { first }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const ID: TransferId = TransferId(7);

    fn new_file(folder: &str, name: &str, size: u64) -> NewFile {
        let stamp = FileStamp { size, modified: 0 };
        NewFile { folder: folder.into(), name: name.into(), stamp, from_internet: false }
    }

    #[test]
    fn names_stay_names() {
        for clean in ["Plan.docx", "Übung 3.odt", ".gitignore", "console.txt", "COM10", "a.b.c"] {
            assert!(is_clean_name(clean), "{clean}");
        }
        for unclean in [
            "",
            ".",
            "..",
            "a ",
            "a.",
            "a\\b",
            "a/b",
            "C:",
            "a.txt:hidden",
            "a\0b",
            "a\nb",
            "NUL",
            "con.txt",
            "Aux .md",
            "lpt1",
            "COM²",
            "what?",
            "*.docx",
        ] {
            assert!(!is_clean_name(unclean), "{unclean:?}");
        }
        assert!(is_clean_name(&"ä".repeat(255)) && !is_clean_name(&"ä".repeat(256)));
    }

    #[test]
    fn paths_stay_inside_their_folder() {
        for clean in ["", "Homework", r"Homework\Week 3\Plan.docx"] {
            assert!(is_clean_path(clean), "{clean}");
        }
        for unclean in [
            r"..\secret.txt",
            r"a\..\..\b",
            r"\Windows",
            r"C:\Windows",
            r"a\\b",
            r"a\",
            "a/b",
            r"\\server\share",
        ] {
            assert!(!is_clean_path(unclean), "{unclean}");
        }
        assert!(!is_clean_path(&"a\\".repeat(2000)));
    }

    #[test]
    fn names_from_elsewhere_become_safe() {
        let same = "Where rain comes from.docx";
        assert_eq!(safe_name(same), same);
        assert_eq!(safe_name(r"..\..\evil.exe"), ".._.._evil.exe");
        assert_eq!(safe_name("a.txt:stream"), "a.txt_stream");
        assert_eq!(
            (&*safe_name(".."), &*safe_name(""), &*safe_name("nul.txt")),
            ("_", "_", "_nul.txt")
        );
        // It would look like "photoexe.jpg".
        assert_eq!(safe_name("photo\u{202e}gpj.exe"), "photogpj.exe");
        let long = safe_name(&format!("{}.docx", "long ".repeat(100)));
        assert!(long.ends_with(".docx") && long.len() == 180, "{long}");
    }

    proptest! {
        #[test]
        fn whatever_becomes_a_safe_name_is_clean(name in ".{0,300}") {
            prop_assert!(is_clean_name(&safe_name(&name)), "{:?}", safe_name(&name));
        }

        #[test]
        fn hostile_names_become_clean(name in r"[.\\/: a\u{202e}\x00-\x1f\u{1f600}]{0,300}") {
            prop_assert!(is_clean_name(&safe_name(&name)), "{:?}", safe_name(&name));
        }

        #[test]
        fn times_survive(modified in -116_444_736_000_000_000i64..=200_000_000_000_000_000) {
            let stamp = FileStamp { size: 0, modified };
            let time = stamp.time();
            let back = match time.duration_since(UNIX_EPOCH) {
                Ok(after) => (after.as_nanos() / 100) as i64,
                Err(before) => -((before.duration().as_nanos() / 100) as i64),
            };
            prop_assert_eq!(back, modified);
        }
    }

    #[test]
    fn programs_are_known_by_their_ending() {
        for program in ["Setup.EXE", "run.ps1", "lesson.docx.bat", "game.jar", "x.exe. "] {
            assert!(is_program(program), "{program}");
        }
        for other in ["Plan.docx", "exe", "exe.txt", "Archive.zip", "page.html"] {
            assert!(!is_program(other), "{other}");
        }
    }

    #[test]
    fn sizes_are_easy_to_read() {
        let cases = [
            (0, "0 bytes"),
            (1, "1 byte"),
            (999, "999 bytes"),
            (1000, "1.0 KB"),
            (1536, "1.5 KB"),
            (10 * 1024, "10 KB"),
            (1023 * 1024, "1.0 MB"),
            (3_565_158, "3.4 MB"),
            (4 * 1024 * 1024 * 1024, "4.0 GB"),
            (u64::MAX, "16384 PB"),
        ];
        for (bytes, words) in cases {
            assert_eq!(amount(bytes), words);
        }
        assert_eq!((&*first_of("a", 1), &*first_of("a", 3)), ("a", "a and 2 more"));
        assert_eq!(summary("Plan.docx", 1, 1), "Plan.docx");
        assert_eq!(summary("Project", 1, 12), "Project, 12 files");
        assert_eq!(summary("Project", 2, 13), "Project and 1 more, 13 files");
        assert_eq!(summary("Empty", 1, 0), "Empty");
    }

    #[test]
    fn places_are_called_what_people_call_them() {
        let at = |folder, below: &str| Location { folder, below: below.into() };
        assert_eq!(at(Folder::Documents, "").to_string(), "Documents");
        assert_eq!(at(Folder::Desktop, r"Lesson 3\Data").to_string(), r"Desktop\Lesson 3\Data");
        let drive = at(Folder::Other(r"D:\".into()), "Lessons");
        assert_eq!(drive.to_string(), r"D:\Lessons");
        assert!(drive.is_valid());
        assert!(
            !at(Folder::Desktop, "..").is_valid() && !at(Folder::Other(" ".into()), "").is_valid()
        );
    }

    #[test]
    fn only_sensible_commands_are_valid() {
        let delivery = |name: &str, files, then| {
            let to = Location::default();
            let if_there = IfThere::KeepBoth;
            FileCommand::Deliver(Delivery {
                id: ID,
                to,
                if_there,
                then,
                name: name.into(),
                items: files,
                files,
                bytes: 9,
            })
        };
        assert!(delivery("Plan.docx", 1, Afterwards::OpenFile).is_valid());
        assert!(delivery("Plan.docx", 3, Afterwards::ShowFolder).is_valid());
        assert!(!delivery("Plan.docx", 3, Afterwards::OpenFile).is_valid());
        assert!(!delivery(r"..\Plan.docx", 1, Afterwards::Nothing).is_valid());

        let put = |file, bytes: &'static [u8]| {
            FileCommand::Put { id: ID, file, bytes: Bytes::from_static(bytes) }.is_valid()
        };
        assert!(
            put(new_file("Project", "a.txt", 5), b"hello") && put(new_file("", "a.txt", 0), b"")
        );
        assert!(!put(new_file("Project", "a.txt", 6), b"hello"));
        assert!(!put(new_file(r"..\Project", "a.txt", 5), b"hello"));
        assert!(!FileCommand::Part { id: ID, offset: 0, bytes: Bytes::new() }.is_valid());
        assert!(!FileCommand::MakeFolder { id: ID, path: String::new(), fresh: true }.is_valid());

        let find = |names: &[&str]| {
            let names = names.iter().map(|&name| name.to_owned()).collect();
            FileCommand::Find(Search { id: ID, at: Location::default(), names, deep: true })
                .is_valid()
        };
        assert!(find(&[]) && find(&["*.docx", "rain"]) && !find(&[" "]) && !find(&[r"..\*"]));

        let take = |files: Vec<String>| {
            FileCommand::Take { id: ID, from: Location::default(), files }.is_valid()
        };
        assert!(take(vec![r"Homework\Plan.docx".into()]));
        assert!(!take(vec![]) && !take(vec![String::new()]) && !take(vec!["..".into()]));
        assert!(!take(vec!["a".into(); MOST_FILES + 1]));
    }

    #[test]
    fn mistakes_that_hit_everyone_need_an_administrator() {
        let deliver = |name: &str, then| {
            let (to, if_there) = (Location::default(), IfThere::default());
            let (name, items) = (name.into(), 1);
            let delivery = Delivery { id: ID, to, if_there, then, name, items, files: 1, bytes: 1 };
            FileCommand::Deliver(delivery).required_role()
        };
        assert_eq!(deliver("Plan.docx", Afterwards::OpenFile), Role::Teacher);
        assert_eq!(deliver("setup.exe", Afterwards::Nothing), Role::Teacher);
        assert_eq!(deliver("setup.exe", Afterwards::OpenFile), Role::Admin);
        let delete = FileCommand::Delete { from: Location::default(), files: vec!["a".into()] };
        assert_eq!(delete.required_role(), Role::Admin);
    }

    #[test]
    fn a_full_part_fits_through_the_channel_for_files() {
        let bytes = Bytes::from(vec![0xAB; PART_SIZE]);
        let command = crate::Command::Files(FileCommand::Part { id: ID, offset: u64::MAX, bytes });
        let id = crate::RequestId(u32::MAX);
        let command = crate::SealedCommand::new(&command).unwrap();
        let message = crate::encode(&crate::ToStudent::Request { id, command }).unwrap();
        assert!(message.len() < crate::frame::Channel::Bulk.max_message());
        // The longest list fits as well.
        assert!(MOST_PATH_TEXT + MOST_FILES * 16 < crate::frame::Channel::Bulk.max_message());
    }
}
