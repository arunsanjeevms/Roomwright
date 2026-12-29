//! What hardware belongs to a PC, and what has gone missing from it.
//!
//! The PC itself looks, also while no console is connected and right after it was
//! switched on. All times are in milliseconds since 1970.

use serde::{Deserialize, Serialize};

/// So many changes at most does a PC remember.
pub const MOST_CHANGES: usize = 100;
/// More parts than this no PC has.
pub const MOST_PARTS: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PartKind {
    /// The PC as a whole, with the number on its case.
    Pc,
    Board,
    Processor,
    Memory,
    /// A drive inside the PC, or one that isn't meant to be carried around.
    Drive,
    /// Reads and writes discs.
    Optical,
    Graphics,
    Network,
    Battery,
    Screen,
    Keyboard,
    Mouse,
    /// Also a receiver that serves both of them.
    Receiver,
    Camera,
    Sound,
    Printer,
    Other,
    /// Something to carry files around.
    Stick,
    /// A phone, a tablet or a music player.
    Phone,
}

impl PartKind {
    /// Things that belong to people rather than to a PC. Nobody has to know when they
    /// come and go.
    pub fn is_personal(self) -> bool {
        matches!(self, Self::Stick | Self::Phone)
    }

    /// Whether it sits inside the case, so that somebody had to open the PC.
    pub fn is_inside(self) -> bool {
        use PartKind::{Battery, Board, Drive, Graphics, Memory, Network, Optical, Pc, Processor};
        matches!(
            self,
            Pc | Board | Processor | Memory | Drive | Optical | Graphics | Network | Battery
        )
    }

    /// Such as "memory", within a sentence.
    pub fn label(self) -> &'static str {
        match self {
            Self::Pc => "PC",
            Self::Board => "mainboard",
            Self::Processor => "processor",
            Self::Memory => "memory",
            Self::Drive => "drive",
            Self::Optical => "disc drive",
            Self::Graphics => "graphics card",
            Self::Network => "network card",
            Self::Battery => "battery",
            Self::Screen => "screen",
            Self::Keyboard => "keyboard",
            Self::Mouse => "mouse",
            Self::Receiver => "receiver",
            Self::Camera => "camera",
            Self::Sound => "sound device",
            Self::Printer => "printer",
            Self::Other => "device",
            Self::Stick => "USB drive",
            Self::Phone => "phone or tablet",
        }
    }
}

/// Something that a PC consists of or that is plugged into it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Part {
    pub kind: PartKind,
    /// Tells it from others, and stays the same wherever it is plugged in. Two of a kind
    /// without a serial number have the same one. Up to the first ":" it says how the
    /// PC found it.
    pub id: String,
    /// Who made it and what it is called there.
    pub name: String,
    /// Not everything has one that a PC can read.
    #[serde(default)]
    pub serial: Option<String>,
    /// Where it sits, such as "DIMM A1".
    #[serde(default)]
    pub place: Option<String>,
    /// How much memory or a drive holds, in bytes.
    #[serde(default)]
    pub size: Option<u64>,
}

/// When something went missing, as closely as the PC can tell.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Loss {
    /// It was still there. If the PC was off afterwards, that may be long before it
    /// was noticed.
    pub last_seen: i64,
    pub noticed: i64,
    /// Who was signed in then, or before that.
    #[serde(default)]
    pub last_user: Option<LastUser>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LastUser {
    /// The name of their Windows account.
    pub name: String,
    /// Up to when they were signed in, as far as that was before the loss.
    pub until: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Standing {
    /// It belongs to this PC, and it's there.
    Here,
    /// It's there, but nobody has said that it belongs to this PC.
    Extra,
    /// It belongs to this PC, but it isn't there.
    Missing(Loss),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedPart {
    pub part: Part,
    pub standing: Standing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PartEvent {
    Lost(Loss),
    /// It had been missing.
    Returned,
    /// It is new here.
    Appeared,
    /// Since then it belongs to this PC, because this teacher said so.
    Added {
        by: String,
    },
    /// Since then it doesn't belong to this PC any more, because this teacher said so.
    Removed {
        by: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartChange {
    pub at: i64,
    pub part: Part,
    pub event: PartEvent,
}

/// How things stand with the hardware of a PC. Every console is told.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EquipmentState {
    /// Since when this PC has kept its list. `None` until it has looked once.
    pub since: Option<i64>,
    pub parts: Vec<ListedPart>,
    /// The oldest first.
    pub changes: Vec<PartChange>,
    /// Why this can't be relied on, as a sentence.
    pub problem: Option<String>,
}

impl EquipmentState {
    pub fn missing(&self) -> impl Iterator<Item = (&Part, &Loss)> {
        self.parts.iter().filter_map(|listed| match &listed.standing {
            Standing::Missing(loss) => Some((&listed.part, loss)),
            Standing::Here | Standing::Extra => None,
        })
    }
}

/// The PC knows parts by their ID. The rest is for the log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EquipmentCommand {
    /// Looks right away, instead of within half a minute.
    Look,
    /// These are there, and from now on they belong to the PC.
    Add(Vec<Part>),
    /// These don't belong to the PC any more: the ones that are missing, or if none is
    /// missing, the ones that are there.
    Remove(Vec<Part>),
    /// Whatever is there belongs to the PC, and nothing else. Things to carry around
    /// stay as they are.
    AsItIs,
}

impl EquipmentCommand {
    /// What it is about, for the action log.
    pub(crate) fn in_words(&self) -> Option<String> {
        let (Self::Add(parts) | Self::Remove(parts)) = self else { return None };
        let names: Vec<_> = parts.iter().map(|part| part.name.as_str()).collect();
        Some(names.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(kind: PartKind, name: &str) -> Part {
        let id = format!("test:{name}");
        Part { kind, id, name: name.into(), serial: None, place: None, size: None }
    }

    #[test]
    fn only_missing_parts_are_missing() {
        let loss = Loss { last_seen: 1, noticed: 2, last_user: None };
        let listed = |name, standing| ListedPart { part: part(PartKind::Mouse, name), standing };
        let state = EquipmentState {
            parts: vec![
                listed("a", Standing::Here),
                listed("b", Standing::Missing(loss.clone())),
                listed("c", Standing::Extra),
            ],
            ..EquipmentState::default()
        };
        let missing: Vec<_> = state.missing().map(|(part, loss)| (&*part.name, loss)).collect();
        assert_eq!(missing, [("b", &loss)]);
    }

    #[test]
    fn what_people_carry_around_is_theirs() {
        assert!(PartKind::Phone.is_personal() && !PartKind::Drive.is_personal());
        assert!(PartKind::Memory.is_inside() && !PartKind::Mouse.is_inside());
    }

    #[test]
    fn the_log_says_which_parts_it_was_about() {
        let parts = vec![part(PartKind::Mouse, "Logitech M90"), part(PartKind::Screen, "Dell P24")];
        let words = EquipmentCommand::Remove(parts).in_words();
        assert_eq!(words.as_deref(), Some("Logitech M90, Dell P24"));
        assert_eq!(EquipmentCommand::AsItIs.in_words(), None);
    }
}
