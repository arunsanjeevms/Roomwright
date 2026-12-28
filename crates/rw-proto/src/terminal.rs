//! A command line on a student PC that a teacher types into from afar.
//!
//! It belongs to the connection. What the programs there write comes in pieces, and
//! only so many are on their way at once: a program that writes without end then
//! waits, instead of filling up the way for everything else.

use bytes::Bytes;
use serde::{Deserialize, Serialize};

use crate::TerminalId;

/// The most output in one piece, in bytes.
pub const PIECE_SIZE: usize = 8 * 1024;
/// So many pieces may be on their way before the console has seen them.
pub const PIECES_AHEAD: u32 = 8;
/// The most that can be typed or pasted at once, in bytes.
pub const LONGEST_INPUT: usize = 64 * 1024;

/// The program that reads the commands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Shell {
    #[default]
    CommandPrompt,
    PowerShell,
}

impl Shell {
    pub fn label(self) -> &'static str {
        match self {
            Self::CommandPrompt => "Command Prompt",
            Self::PowerShell => "PowerShell",
        }
    }
}

/// How many letters fit side by side, and how many lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSize {
    pub columns: u16,
    pub rows: u16,
}

impl TerminalSize {
    const SMALLEST: Self = Self { columns: 20, rows: 4 };
    const LARGEST: Self = Self { columns: 500, rows: 200 };

    /// The nearest size that a PC accepts.
    pub fn new(columns: u16, rows: u16) -> Self {
        Self {
            columns: columns.clamp(Self::SMALLEST.columns, Self::LARGEST.columns),
            rows: rows.clamp(Self::SMALLEST.rows, Self::LARGEST.rows),
        }
    }

    pub fn is_valid(self) -> bool {
        self == Self::new(self.columns, self.rows)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerminalCommand {
    Open {
        id: TerminalId,
        shell: Shell,
        size: TerminalSize,
    },
    /// Keys, in the way that terminals write them down.
    Type {
        id: TerminalId,
        keys: String,
    },
    Resize {
        id: TerminalId,
        size: TerminalSize,
    },
    /// So many more pieces have arrived, and as many new ones may follow.
    Seen {
        id: TerminalId,
        pieces: u32,
    },
    /// Ends it, with every program that was started in it.
    Close(TerminalId),
}

impl TerminalCommand {
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Open { size, .. } | Self::Resize { size, .. } => size.is_valid(),
            Self::Type { keys, .. } => keys.len() <= LONGEST_INPUT,
            Self::Seen { pieces, .. } => (1..=PIECES_AHEAD).contains(pieces),
            Self::Close(_) => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerminalEvent {
    /// Text with instructions in between, such as where the next letter goes. A
    /// piece may end in the middle of a letter.
    Output { id: TerminalId, piece: Bytes },
    /// The command line is no longer there, perhaps because someone typed `exit`.
    Ended(TerminalId),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sensible_wishes_count() {
        let id = TerminalId(1);
        let size = |columns, rows| TerminalSize { columns, rows };
        for (command, is_valid) in [
            (TerminalCommand::Resize { id, size: size(80, 25) }, true),
            (TerminalCommand::Resize { id, size: size(0, 25) }, false),
            (TerminalCommand::Resize { id, size: size(80, 2000) }, false),
            (TerminalCommand::Type { id, keys: "a".repeat(LONGEST_INPUT) }, true),
            (TerminalCommand::Type { id, keys: "a".repeat(LONGEST_INPUT + 1) }, false),
            (TerminalCommand::Seen { id, pieces: 0 }, false),
            (TerminalCommand::Seen { id, pieces: u32::MAX }, false),
            (TerminalCommand::Seen { id, pieces: PIECES_AHEAD }, true),
        ] {
            assert_eq!(command.is_valid(), is_valid);
        }
        assert_eq!(TerminalSize::new(3, 900), size(20, 200));
        assert!(TerminalSize::new(3, 900).is_valid());
    }
}
