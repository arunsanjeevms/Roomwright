//! Which programs a student may use.

use std::fmt;

use serde::{Deserialize, Serialize};

pub use crate::essential::TrustedDirs;
use crate::{
    essential,
    lists::{self, Import},
    paths, wildcard,
};

/// How a list is used. Apps and websites share these modes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ListMode {
    /// Everything is allowed and the list is ignored.
    #[default]
    Open,
    /// Only what is on the list is blocked.
    BlockListed,
    /// Only what is on the list is allowed.
    OnlyListed,
    /// Nothing is allowed and the list is ignored.
    BlockAll,
}

impl ListMode {
    /// `find` returns the entry that matches, if there is one. It only runs when
    /// the answer depends on it.
    pub(crate) fn judge(self, find: impl FnOnce() -> Option<String>) -> Verdict {
        match self {
            ListMode::Open => Verdict::Allowed,
            ListMode::BlockListed => match find() {
                Some(entry) => Verdict::Blocked(BlockReason::Pattern(entry)),
                None => Verdict::Allowed,
            },
            ListMode::OnlyListed if find().is_some() => Verdict::Allowed,
            ListMode::OnlyListed | ListMode::BlockAll => Verdict::Blocked(BlockReason::Mode(self)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Allowed,
    Blocked(BlockReason),
}

impl Verdict {
    pub fn is_allowed(&self) -> bool {
        matches!(self, Verdict::Allowed)
    }
}

/// Why something is blocked, for the teacher's screen and the log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BlockReason {
    /// This entry in the list matched.
    Pattern(String),
    /// This keyword is in the page's title.
    Keyword(String),
    /// Nothing in the list allows it, or nothing is allowed at all.
    Mode(ListMode),
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PatternError {
    #[error("type the name of a program, such as game.exe")]
    Empty,
    #[error("this matches every program; to block them all, change the mode instead")]
    TooBroad,
    #[error("the name of a program can't contain {0:?}")]
    BadCharacter(char),
    #[error(r"start a folder with its drive, as in C:\Games, or with *\ for any drive")]
    NotAFullPath,
}

/// One entry in a list of apps.
///
/// - `game.exe`, or just `game`, is a program with that name in any folder.
/// - `game*.exe` uses `*` for any run of characters and `?` for exactly one.
/// - `C:\Games` or `C:\Games\*` is everything in that folder and the folders
///   inside it. `*\Games` is the same on any drive.
///
/// Capitals make no difference. In a list of the only apps allowed, prefer a
/// folder that students can't write to: a name alone also fits any program they
/// give that name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct AppPattern(String);

impl AppPattern {
    pub fn parse(text: &str) -> Result<Self, PatternError> {
        let text = without_quotes(text.trim());
        if let Some(bad) = text.chars().find(|&c| c.is_control() || r#""<>|"#.contains(c)) {
            return Err(PatternError::BadCharacter(bad));
        }
        // Judged by what was typed: tidying makes `\Games` and `Games\` look like
        // the name of a program.
        let names_a_folder = text.contains(['\\', '/', ':']);
        let pattern = Self(tidy_ending(text));
        if pattern.0.is_empty() {
            Err(PatternError::Empty)
        } else if pattern.is_too_broad() {
            Err(PatternError::TooBroad)
        } else if names_a_folder && !(pattern.is_path() && pattern.could_be_full()) {
            Err(PatternError::NotAFullPath)
        } else {
            Ok(pattern)
        }
    }

    fn is_path(&self) -> bool {
        self.0.contains(['\\', ':'])
    }

    fn could_be_full(&self) -> bool {
        // A `?` can only stand for the drive letter.
        paths::is_full(&self.0) || self.0.starts_with('*') || self.0.starts_with("?:")
    }

    /// Whether this would match any program at all. The program it is tried on
    /// is spelled with a character no pattern may contain, so that nothing but
    /// wildcards can match its name.
    fn is_too_broad(&self) -> bool {
        const UNTYPABLE: &str = "\u{1}";
        let name = UNTYPABLE.repeat(self.0.chars().count()) + ".exe";
        let path = format!(r"{UNTYPABLE}:\{name}\{name}");
        stem(&self.0).is_empty() || self.matches_file(&name, Some(&path))
    }

    fn matches_file(&self, name: &str, path: Option<&str>) -> bool {
        if self.is_path() {
            path.is_some_and(|path| {
                wildcard::matches(&self.0, path)
                    || wildcard::matches(&format!(r"{}\*", self.0), path)
            })
        } else {
            wildcard::matches(&self.0, name) || wildcard::matches(&self.0, stem(name))
        }
    }

    fn matches_product(&self, product: &str) -> bool {
        // Everything that comes with Windows shares one product name, so it says
        // nothing about which program this is. The words around this part change
        // with the language.
        let is_windows = product.contains("Microsoft® Windows®");
        !is_windows && !self.is_path() && wildcard::matches(stem(&self.0), product.trim())
    }

    /// Whether this names a single program, so that entries can be counted.
    pub(crate) fn is_one_app(&self) -> bool {
        !self.0.contains(['*', '?']) && (!self.is_path() || stem(&self.0) != self.0)
    }
}

/// Tidies a path and removes spaces at its end, which Windows ignores in names.
fn tidy_ending(text: &str) -> String {
    let mut path = paths::tidy(text);
    while path.ends_with(char::is_whitespace) {
        path = paths::tidy(path.trim_end());
    }
    path
}

/// Explorer's "Copy as path" puts quotes around what it copies.
fn without_quotes(text: &str) -> &str {
    text.strip_prefix('"').and_then(|text| text.strip_suffix('"')).unwrap_or(text).trim()
}

/// A file name without `.exe` at the end.
fn stem(name: &str) -> &str {
    name.len()
        .checked_sub(".exe".len())
        .and_then(|cut| name.split_at_checked(cut))
        .filter(|(_, ending)| ending.eq_ignore_ascii_case(".exe"))
        .map_or(name, |(stem, _)| stem)
}

/// Reads a list with one pattern on each line. Empty lines are skipped, and so are
/// those that start with a `#`. A name that starts with one needs quotes around it.
pub fn import(text: &str) -> Import<AppPattern, PatternError> {
    lists::read(text, |line| match line.trim_start() {
        "" => Ok(None),
        line if line.starts_with('#') => Ok(None),
        line => AppPattern::parse(line).map(Some),
    })
}

/// Writes a list that [`import`] reads back.
pub fn export(patterns: &[AppPattern]) -> String {
    let line = |AppPattern(text): &AppPattern| match text.starts_with('#') {
        true => format!("\"{text}\"\n"),
        false => format!("{text}\n"),
    };
    patterns.iter().map(line).collect()
}

impl fmt::Display for AppPattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl TryFrom<String> for AppPattern {
    type Error = PatternError;

    fn try_from(text: String) -> Result<Self, PatternError> {
        Self::parse(&text)
    }
}

impl From<AppPattern> for String {
    fn from(pattern: AppPattern) -> Self {
        pattern.0
    }
}

/// What is known about one running program. This is a view for a single check,
/// so unlike the rules it is never stored or sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppFacts<'a> {
    /// The file name, such as `game.exe`.
    pub exe_name: &'a str,
    /// Where the file is, as a normal path with a drive letter and long folder
    /// names. `None` if Windows won't say.
    ///
    /// Without it, an essential program is recognised by its name alone and
    /// patterns that name a folder don't match. A student's own programs always
    /// have a path that a service can read, so look it up from there.
    pub full_path: Option<&'a str>,
    /// The product name written in the file.
    pub product_name: Option<&'a str>,
    pub trusted: &'a TrustedDirs,
}

/// Which programs are allowed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppPolicy {
    pub mode: ListMode,
    pub patterns: Vec<AppPattern>,
}

impl AppPolicy {
    /// Decides whether a program may run. The ones that Windows, accessibility
    /// or Roomwright depend on always may.
    ///
    /// Ask only about programs a student opens, which means those with a window
    /// in their session. Drivers and updaters run there too, and the stricter
    /// modes would stop them.
    pub fn check(&self, app: &AppFacts<'_>) -> Verdict {
        let path = app.full_path.map(paths::tidy).filter(|path| paths::is_full(path));
        if essential::is_essential(app.exe_name, path.as_deref(), app.trusted) {
            return Verdict::Allowed;
        }
        // The product name catches a blocked program that has been renamed. It
        // never gets one allowed, because anyone can write a name into a file.
        let product = app.product_name.filter(|_| self.mode == ListMode::BlockListed);
        self.mode.judge(|| {
            let matches = |pattern: &&AppPattern| {
                pattern.matches_file(app.exe_name, path.as_deref())
                    || product.is_some_and(|product| pattern.matches_product(product))
            };
            self.patterns.iter().find(matches).map(ToString::to_string)
        })
    }

    pub fn is_unrestricted(&self) -> bool {
        match self.mode {
            ListMode::Open => true,
            ListMode::BlockListed => self.patterns.is_empty(),
            ListMode::OnlyListed | ListMode::BlockAll => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn dirs() -> TrustedDirs {
        TrustedDirs::new(r"C:\Windows", r"C:\Program Files\Roomwright").unwrap()
    }

    fn policy(mode: ListMode, patterns: &[&str]) -> AppPolicy {
        let patterns = patterns.iter().map(|text| AppPattern::parse(text).unwrap()).collect();
        AppPolicy { mode, patterns }
    }

    /// Checks a program by its path, without a product name.
    fn check(policy: &AppPolicy, path: &str) -> Verdict {
        let exe_name = path.rsplit('\\').next().unwrap();
        policy.check(&AppFacts {
            exe_name,
            full_path: Some(path),
            product_name: None,
            trusted: &dirs(),
        })
    }

    fn blocked_by(pattern: &str) -> Verdict {
        Verdict::Blocked(BlockReason::Pattern(pattern.to_owned()))
    }

    const ALL_MODES: [ListMode; 4] =
        [ListMode::Open, ListMode::BlockListed, ListMode::OnlyListed, ListMode::BlockAll];

    #[test]
    fn each_mode_does_what_it_says() {
        let list = ["game.exe"];
        let (game, word) = (r"D:\game.exe", r"C:\Program Files\Office\winword.exe");
        assert!(check(&policy(ListMode::Open, &list), game).is_allowed());

        let block = policy(ListMode::BlockListed, &list);
        assert_eq!(check(&block, game), blocked_by("game.exe"));
        assert!(check(&block, word).is_allowed());

        let only = policy(ListMode::OnlyListed, &list);
        assert!(check(&only, game).is_allowed());
        let not_listed = Verdict::Blocked(BlockReason::Mode(ListMode::OnlyListed));
        assert_eq!(check(&only, word), not_listed);

        let all = policy(ListMode::BlockAll, &list);
        assert_eq!(check(&all, game), Verdict::Blocked(BlockReason::Mode(ListMode::BlockAll)));
    }

    #[test]
    fn names_match_in_any_folder_and_any_case() {
        let block = policy(ListMode::BlockListed, &["Game.exe", "mine*craft*.exe"]);
        assert_eq!(check(&block, r"D:\stuff\GAME.EXE"), blocked_by("Game.exe"));
        assert_eq!(check(&block, r"C:\MineCraftLauncher.exe"), blocked_by("mine*craft*.exe"));
        assert!(check(&block, r"C:\gamer.exe").is_allowed());
        assert!(check(&block, r"C:\game.exe\notes.exe").is_allowed());
    }

    #[test]
    fn exe_can_be_left_out() {
        let block = policy(ListMode::BlockListed, &["steam", "level?", "node.v2"]);
        for path in [r"C:\steam.exe", r"C:\level1.EXE", r"C:\node.v2.exe", r"C:\steam"] {
            assert!(!check(&block, path).is_allowed(), "{path}");
        }
        assert!(check(&block, r"C:\steamer.exe").is_allowed());
    }

    #[test]
    fn a_folder_covers_everything_inside_it() {
        for pattern in [r"C:\Games", r"C:\Games\", r"C:\Games\*", "c:/games/*", r"*\Games"] {
            let block = policy(ListMode::BlockListed, &[pattern]);
            assert!(!check(&block, r"C:\Games\a.exe").is_allowed(), "{pattern}");
            assert!(!check(&block, r"C:\Games\deep\er\a.exe").is_allowed(), "{pattern}");
            assert!(check(&block, r"C:\GamesOld\a.exe").is_allowed(), "{pattern}");
        }
        let one_file = policy(ListMode::BlockListed, &[r"C:\Games\chess.exe"]);
        assert!(!check(&one_file, r"C:\games\Chess.exe").is_allowed());
        assert!(check(&one_file, r"C:\Games\a.exe").is_allowed());
    }

    #[test]
    fn another_spelling_of_the_path_changes_nothing() {
        let block = policy(ListMode::BlockListed, &[r"C:\Games"]);
        for path in [r"\\?\C:\Games\a.exe", r"C:\x\..\Games\a.exe", r"C:/Games/a.exe"] {
            assert!(!check(&block, path).is_allowed(), "{path}");
        }
        let share = policy(ListMode::BlockListed, &[r"\\server\games"]);
        assert!(!check(&share, r"\\?\UNC\server\games\a.exe").is_allowed());
    }

    #[test]
    fn a_copied_path_may_have_quotes() {
        let pattern = AppPattern::parse(r#" "C:\Games\chess.exe" "#).unwrap();
        assert_eq!(pattern.to_string(), r"C:\Games\chess.exe");
    }

    #[test]
    fn unusable_patterns_are_refused() {
        for text in ["", "  ", "\"\"", ".", r"\\"] {
            assert_eq!(AppPattern::parse(text), Err(PatternError::Empty), "{text:?}");
        }
        for text in ["ga|me.exe", "<x>", "a\u{7}b", "one\ntwo", "\"game.exe"] {
            let error = AppPattern::parse(text);
            assert!(matches!(error, Err(PatternError::BadCharacter(_))), "{text:?}");
        }
        for text in [r"Games\*", r"\Games", r"%APPDATA%\x", "C:game.exe", "a:b.exe"] {
            assert_eq!(AppPattern::parse(text), Err(PatternError::NotAFullPath), "{text:?}");
        }
    }

    #[test]
    fn a_folder_without_its_drive_is_not_taken_for_a_program() {
        for text in [r"\Games", r"Games\", "/Games", r"*Games\", r".\game.exe", r"\?\game.exe"] {
            assert_eq!(AppPattern::parse(text), Err(PatternError::NotAFullPath), "{text:?}");
        }
    }

    #[test]
    fn spaces_at_the_end_are_ignored() {
        for text in [r"C:\Games \", r"C:\Games\ \", r"C:\Games\ \ \."] {
            let pattern = AppPattern::parse(text).map(|pattern| pattern.to_string());
            assert_eq!(pattern.as_deref(), Ok(r"C:\Games"), "{text:?}");
        }
        assert_eq!(AppPattern::parse("* /"), Err(PatternError::TooBroad));
    }

    #[test]
    fn patterns_that_match_everything_are_refused() {
        for text in [
            "*",
            "**",
            "*.exe",
            "*.*",
            "?*.exe",
            "*.ex?",
            "*e",
            "*.EXE",
            ".exe",
            r"*\*",
            r"*:\*",
            r"?:\*.exe",
            r"*\",
            r"*\*\*",
            "*?*?*",
        ] {
            assert_eq!(AppPattern::parse(text), Err(PatternError::TooBroad), "{text:?}");
        }
        // Wide, but not everything: one drive, one kind of file, the network.
        for text in [r"D:\", r"D:\*", "*.scr", r"\\*", "a*", "????.exe"] {
            assert!(AppPattern::parse(text).is_ok(), "{text:?}");
        }
    }

    #[test]
    fn essential_programs_survive_every_rule() {
        let explorer = r"C:\Windows\explorer.exe";
        let narrator = r"C:\Windows\System32\Narrator.exe";
        let ours = r"C:\Program Files\Roomwright\roomwright-agent.exe";
        for mode in ALL_MODES {
            let policy = policy(mode, &["explorer.exe", r"C:\Windows\*", "roomwright-*"]);
            for path in [explorer, narrator, ours] {
                assert!(check(&policy, path).is_allowed(), "{mode:?} {path}");
            }
        }
    }

    #[test]
    fn the_rest_of_windows_can_be_blocked() {
        let block = policy(ListMode::BlockListed, &[r"C:\Windows"]);
        assert!(!check(&block, r"C:\Windows\System32\notepad.exe").is_allowed());
        let taskmgr = r"C:\Windows\System32\Taskmgr.exe";
        assert!(!check(&policy(ListMode::BlockAll, &[]), taskmgr).is_allowed());
    }

    #[test]
    fn renaming_a_game_to_an_essential_name_does_not_help() {
        for path in [
            r"C:\Users\kid\explorer.exe",
            r"C:\Windows\Temp\explorer.exe",
            r"E:\Windows\System32\svchost.exe",
            r"C:\Users\kid\roomwright-agent.exe",
        ] {
            assert!(!check(&policy(ListMode::OnlyListed, &[]), path).is_allowed(), "{path}");
            assert!(!check(&policy(ListMode::BlockAll, &[]), path).is_allowed(), "{path}");
        }
    }

    #[test]
    fn a_program_without_a_path_is_judged_by_name() {
        let trusted = dirs();
        let nameless = |exe_name| AppFacts {
            exe_name,
            full_path: None,
            product_name: None,
            trusted: &trusted,
        };
        assert!(policy(ListMode::BlockAll, &[]).check(&nameless("csrss.exe")).is_allowed());
        assert!(!policy(ListMode::BlockAll, &[]).check(&nameless("game.exe")).is_allowed());

        let by_name = policy(ListMode::BlockListed, &["game.exe"]);
        assert!(!by_name.check(&nameless("game.exe")).is_allowed());
        let by_folder = policy(ListMode::BlockListed, &[r"C:\Games"]);
        assert!(by_folder.check(&nameless("game.exe")).is_allowed());
        let only_folder = policy(ListMode::OnlyListed, &[r"C:\Games"]);
        assert!(!only_folder.check(&nameless("game.exe")).is_allowed());
    }

    #[test]
    fn a_path_in_another_format_counts_as_unknown() {
        let device = r"\Device\HarddiskVolume3\Windows\System32\csrss.exe";
        assert!(check(&policy(ListMode::BlockAll, &[]), device).is_allowed());
    }

    #[test]
    fn the_product_name_can_block_but_never_allow() {
        let trusted = dirs();
        let renamed = AppFacts {
            exe_name: "homework.exe",
            full_path: Some(r"C:\Users\kid\homework.exe"),
            product_name: Some("Minecraft Launcher"),
            trusted: &trusted,
        };
        let block = policy(ListMode::BlockListed, &["minecraft*.exe"]);
        assert_eq!(block.check(&renamed), blocked_by("minecraft*.exe"));
        let only = policy(ListMode::OnlyListed, &["minecraft*.exe"]);
        assert!(!only.check(&renamed).is_allowed());
    }

    #[test]
    fn the_product_name_all_of_windows_shares_is_ignored() {
        let trusted = dirs();
        let block = policy(ListMode::BlockListed, &["*windows*", "microsoft*"]);
        for product in
            ["Microsoft® Windows® Operating System", "Betriebssystem Microsoft® Windows®"]
        {
            let paint = AppFacts {
                exe_name: "mspaint.exe",
                full_path: Some(r"C:\Windows\System32\mspaint.exe"),
                product_name: Some(product),
                trusted: &trusted,
            };
            assert!(block.check(&paint).is_allowed(), "{product}");
        }
    }

    #[test]
    fn lists_are_read_and_written_as_text() {
        let text = "\u{FEFF}game.exe\r\n\r\n# Not this week:\r\n  C:\\Games\\\r\nMy #1 Game.exe\n\
                    \"#hash.exe\"\nGames\\\n*\n";
        let import = import(text);
        let entries = ["game.exe", r"C:\Games", "My #1 Game.exe", "#hash.exe"];
        assert_eq!(import.patterns, entries.map(|entry| AppPattern::parse(entry).unwrap()));
        let errors = [(7, PatternError::NotAFullPath), (8, PatternError::TooBroad)];
        assert_eq!(import.errors, errors);
        let written = export(&import.patterns);
        assert_eq!(written, "game.exe\nC:\\Games\nMy #1 Game.exe\n\"#hash.exe\"\n");
    }

    #[test]
    fn entries_that_name_one_app_can_be_counted() {
        let is_one = |text| AppPattern::parse(text).unwrap().is_one_app();
        assert!(is_one("game.exe") && is_one("game") && is_one(r"C:\Games\chess.exe"));
        assert!(!is_one("game*") && !is_one(r"C:\Games"));
    }

    proptest! {
        #[test]
        fn any_text_parses_or_is_refused(text in any::<String>(), name in any::<String>()) {
            if let Ok(pattern) = AppPattern::parse(&text) {
                pattern.matches_file(&name, Some(&name));
                pattern.matches_product(&name);
            }
        }

        /// Text made of the characters that mean something reaches further into
        /// the parser than random text does.
        #[test]
        fn accepted_patterns_keep_their_meaning(text in r#"[aeEx.*?:\\/" %~]{0,14}"#) {
            if let Ok(pattern) = AppPattern::parse(&text) {
                prop_assert_eq!(AppPattern::parse(&pattern.to_string()), Ok(pattern.clone()));
                // `?` can match an unrelated name that happens to be as long.
                let unrelated = pattern.matches_file("zzz.exe", Some(r"Q:\qqqq\zzz.exe"));
                prop_assert!(!unrelated || text.contains('?'));
            }
        }

        #[test]
        fn a_list_survives_export_and_import(
            texts in prop::collection::vec(r#"[a#*.?\\: "]{1,10}"#, 0..6),
        ) {
            let patterns: Vec<_> =
                texts.iter().filter_map(|text| AppPattern::parse(text).ok()).collect();
            let expected = Import { patterns: patterns.clone(), errors: vec![] };
            prop_assert_eq!(import(&export(&patterns)), expected);
        }

        #[test]
        fn essential_programs_survive_any_list(
            mode in prop::sample::select(ALL_MODES.to_vec()),
            texts in prop::collection::vec(r"[a-z*?.]{1,12}|C:\\[A-Za-z*?\\]{0,12}", 0..6),
        ) {
            let patterns = texts.iter().filter_map(|text| AppPattern::parse(text).ok()).collect();
            let policy = AppPolicy { mode, patterns };
            prop_assert!(check(&policy, r"C:\Windows\explorer.exe").is_allowed());
        }
    }
}
