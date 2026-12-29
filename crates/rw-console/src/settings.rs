use std::path::PathBuf;

use jiff::Timestamp;
use rw_link::Token;
use rw_proto::{
    HardwareAddress, PublicKey, Role, Shell,
    files::{Afterwards, IfThere, Location},
};
use serde::{Deserialize, Serialize};

use crate::{RecordingSettings, ReportSettings, RulesSettings, ShareLook, Sorting};

/// Where a desk stands on a room's plan, in desk-sized units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub x: f32,
    pub y: f32,
}

/// A PC that belongs to this console.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnownPc {
    pub key: PublicKey,
    /// What the PC calls itself.
    pub name: String,
    /// What the teacher calls it, if different.
    #[serde(default)]
    pub nickname: Option<String>,
    /// Where to reach it. Without one, the PC connects to us.
    #[serde(default)]
    pub address: Option<String>,
    /// Nested groups, outermost first.
    #[serde(default)]
    pub group: Vec<String>,
    #[serde(default)]
    pub place: Option<Place>,
    /// Its network cards when it was last connected. They wake it up.
    #[serde(default)]
    pub cards: Vec<HardwareAddress>,
}

impl KnownPc {
    pub fn label(&self) -> &str {
        self.nickname.as_deref().filter(|n| !n.trim().is_empty()).unwrap_or(&self.name)
    }
}

/// Lets PCs holding this token join until it expires.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Enrolment {
    pub role: Role,
    pub token: Token,
    pub expires: Timestamp,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Colours {
    /// Whatever Windows uses.
    #[default]
    System,
    Light,
    Dark,
}

/// Where the console's window was, in pixels, and its size without the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowPlace {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub maximised: bool,
}

/// How this teacher likes the console to look.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewSettings {
    pub colours: Colours,
    pub picture_seconds: u32,
    /// JPEG quality of the small pictures, from 1 to 100.
    pub quality: u8,
    pub all_monitors: bool,
    pub grid: bool,
    /// Width of a desk on the board, in logical pixels.
    pub tile: f32,
    pub side_panel: bool,
    /// Where saved pictures go. `None` means the Pictures folder.
    pub picture_folder: Option<PathBuf>,
    pub window: Option<WindowPlace>,
}

impl Default for ViewSettings {
    fn default() -> Self {
        Self {
            colours: Colours::System,
            picture_seconds: 1,
            quality: 70,
            all_monitors: false,
            grid: false,
            tile: 208.0,
            side_panel: true,
            picture_folder: None,
            window: None,
        }
    }
}

/// A question to ask again.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedQuestion {
    pub text: String,
    /// Empty if students answer only in their own words.
    pub choices: Vec<String>,
    pub several: bool,
    pub own_words: bool,
}

/// Keys to press again, as the teacher wrote them down.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeySequence {
    pub name: String,
    pub keys: String,
}

/// What this teacher uses again and again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LessonSettings {
    pub eyes_up_text: String,
    /// The latest first, like the questions.
    pub messages: Vec<String>,
    pub questions: Vec<SavedQuestion>,
    pub sequences: Vec<KeySequence>,
    /// How a shared screen appeared the last time.
    pub share: ShareLook,
}

impl Default for LessonSettings {
    fn default() -> Self {
        Self {
            eyes_up_text: "Eyes up, please".into(),
            messages: Vec::new(),
            questions: Vec::new(),
            sequences: Vec::new(),
            share: ShareLook::default(),
        }
    }
}

/// A website, program, document or folder, as the teacher typed it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenedThing {
    pub what: String,
    /// For programs. Usually empty.
    pub options: String,
}

/// What this teacher used the last time to look after the PCs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunSettings {
    /// The latest first.
    pub opened: Vec<OpenedThing>,
    /// How many seconds students get before their PC is switched off.
    pub countdown: u16,
    /// Which kind of command line opens.
    pub shell: Shell,
}

impl Default for RunSettings {
    fn default() -> Self {
        Self { opened: Vec::new(), countdown: 60, shell: Shell::default() }
    }
}

/// How files were handed out and collected the last time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileSettings {
    /// In kilobytes per second, for all PCs together.
    pub fastest: Option<u32>,
    pub if_there: IfThere,
    pub then: Afterwards,
    pub sorting: Sorting,
    /// Looks into the folders inside as well.
    pub deep: bool,
    /// Names or patterns that were looked for, the latest first.
    pub sought: Vec<String>,
    /// Where collected files go. `None` means a folder in Documents.
    pub into: Option<PathBuf>,
    pub to: Location,
    pub from: Location,
}

impl Default for FileSettings {
    fn default() -> Self {
        Self {
            fastest: None,
            if_there: IfThere::default(),
            then: Afterwards::default(),
            sorting: Sorting::default(),
            deep: true,
            sought: Vec::new(),
            into: None,
            to: Location::default(),
            from: Location::default(),
        }
    }
}

impl FileSettings {
    /// In bytes per second.
    pub fn speed_limit(&self) -> Option<u64> {
        self.fastest.map(|kilobytes| u64::from(kilobytes) * 1024)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConsoleSettings {
    pub school: String,
    /// Shown to students whenever this console can see their screen.
    pub display_name: String,
    /// Listens for PCs that have to connect to us. `None` turns that off.
    pub listen_port: Option<u16>,
    pub view: ViewSettings,
    pub lesson: LessonSettings,
    pub run: RunSettings,
    pub files: FileSettings,
    pub rules: RulesSettings,
    pub recording: RecordingSettings,
    pub reports: ReportSettings,
    pub enrolments: Vec<Enrolment>,
    pub pcs: Vec<KnownPc>,
}

impl ConsoleSettings {
    pub fn pc(&self, key: &PublicKey) -> Option<&KnownPc> {
        self.pcs.iter().find(|pc| pc.key == *key)
    }

    pub(crate) fn pc_mut(&mut self, key: &PublicKey) -> Option<&mut KnownPc> {
        self.pcs.iter_mut().find(|pc| pc.key == *key)
    }

    /// Whether `proof` shows that a PC holds a token that is still valid.
    pub(crate) fn admits(
        &self,
        binding: &[u8; 32],
        student: &PublicKey,
        proof: &[u8; 32],
        now: Timestamp,
    ) -> bool {
        self.enrolments
            .iter()
            .filter(|enrolment| enrolment.expires > now)
            .any(|enrolment| enrolment.token.verify(binding, student, proof))
    }
}

#[cfg(test)]
mod tests {
    use jiff::ToSpan;

    use super::*;

    #[test]
    fn only_an_unexpired_token_admits_a_new_pc() {
        let now: Timestamp = "2026-12-27T09:00:00Z".parse().unwrap();
        let token = Token::generate().unwrap();
        let expires = now + 1.hour();
        let mut settings = ConsoleSettings::default();
        settings.enrolments.push(Enrolment { role: Role::Teacher, token: token.clone(), expires });

        let (binding, pc) = ([1; 32], PublicKey([2; 32]));
        let proof = token.prove(&binding, &pc);
        assert!(settings.admits(&binding, &pc, &proof, now));
        assert!(!settings.admits(&binding, &pc, &proof, expires));
        assert!(!settings.admits(&binding, &pc, &[0; 32], now));
        assert!(!ConsoleSettings::default().admits(&binding, &pc, &proof, now));
    }

    #[test]
    fn a_blank_nickname_falls_back_to_the_pc_name() {
        let mut pc = KnownPc {
            key: PublicKey([1; 32]),
            name: "LAB-04".into(),
            nickname: Some("  ".into()),
            address: None,
            group: vec![],
            place: None,
            cards: vec![],
        };
        assert_eq!(pc.label(), "LAB-04");
        pc.nickname = Some("Window seat".into());
        assert_eq!(pc.label(), "Window seat");
    }
}
