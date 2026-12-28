//! How far files are on their way, in words.

use std::path::Path;

use rw_console::{Direction, Progress, Transfer, TransferState};
use rw_proto::{
    PublicKey, TransferId,
    files::{FileProblem, amount, first_of},
};

use crate::{
    app::{capital, not_done},
    ui::{TransferRow, TransferStep, TransferView},
};

/// What the PCs of a transfer are called.
pub type Names<'a> = &'a dyn Fn(&PublicKey) -> String;

pub fn text_of(id: TransferId) -> String {
    format!("{:016x}", id.0)
}

pub fn id_of(text: &str) -> Option<TransferId> {
    u64::from_str_radix(text, 16).ok().map(TransferId)
}

pub fn is_over(transfer: &Transfer) -> bool {
    transfer.pcs.iter().all(|progress| progress.state.is_over())
}

/// Everything arrived, and nothing went wrong.
fn is_fine(progress: &Progress) -> bool {
    progress.state == TransferState::Done && progress.problems.is_empty()
}

fn has_trouble(progress: &Progress) -> bool {
    !progress.problems.is_empty() || matches!(progress.state, TransferState::Failed(_))
}

/// How much of it has arrived, from 0 to 1.
pub fn share(progress: &Progress) -> f32 {
    match progress.of_bytes {
        _ if progress.state == TransferState::Done => 1.0,
        // Empty files, or nobody knows yet how much it is.
        0 if progress.of_files == 0 => 0.0,
        0 => (progress.files + progress.kept) as f32 / progress.of_files as f32,
        all => (progress.bytes as f64 / all as f64) as f32,
    }
}

/// Folders inside the teacher's own Documents are named the short way.
pub fn view(transfer: &Transfer, names: Names, documents: &Path) -> TransferView {
    let is_over = is_over(transfer);
    let doing = match (transfer.direction, is_over) {
        (Direction::ToStudents, false) => "Handing out",
        (Direction::ToStudents, true) => "Handed out",
        (Direction::FromStudents, false) => "Collecting",
        (Direction::FromStudents, true) => "Collected",
    };
    let shares: f32 = transfer.pcs.iter().map(share).sum();
    TransferView {
        id: text_of(transfer.id).into(),
        title: transfer.title.as_str().into(),
        heading: format!("{doing} {}", transfer.title).into(),
        place: match (transfer.direction, &transfer.folder) {
            (Direction::FromStudents, Some(folder)) => {
                let folder = match folder.strip_prefix(documents) {
                    Ok(below) => Path::new("Documents").join(below),
                    Err(_) => folder.clone(),
                };
                format!("From {} into {}", transfer.place, folder.display()).into()
            }
            _ => format!("Into {}", transfer.place).into(),
        },
        note: note(transfer, names).into(),
        share: shares / transfer.pcs.len().max(1) as f32,
        collects: transfer.direction == Direction::FromStudents,
        going: !is_over,
        warns: transfer.pcs.iter().any(has_trouble),
        can_retry: transfer.pcs.iter().any(|progress| progress.can_retry),
        has_files: transfer.pcs.iter().any(|progress| progress.files > 0),
    }
}

/// One line about all PCs together.
fn note(transfer: &Transfer, names: Names) -> String {
    let all = transfer.pcs.len();
    if let [only] = transfer.pcs.as_slice() {
        return format!("{}: {}", names(&only.pc), lowered(&state_in_words(only, transfer)));
    }
    let fine = transfer.pcs.iter().filter(|progress| is_fine(progress)).count();
    let mut note = match (transfer.direction, fine == all) {
        (Direction::ToStudents, true) => format!("All {all} students have {}", them(transfer)),
        (Direction::ToStudents, false) => {
            format!("{fine} of {all} students have {}", them(transfer))
        }
        (Direction::FromStudents, true) => format!("From all {all} students"),
        (Direction::FromStudents, false) => format!("From {fine} of {all} students so far"),
    };
    if is_over(transfer) {
        note = note.trim_end_matches(" so far").to_owned();
    }
    let count = |is_it: fn(&Progress) -> bool| transfer.pcs.iter().filter(|p| is_it(p)).count();
    match count(has_trouble) {
        0 => {}
        1 => note.push_str(". 1 needs a look"),
        more => note.push_str(&format!(". {more} need a look")),
    }
    match count(|progress| progress.state == TransferState::Stopped) {
        0 => {}
        stopped => note.push_str(&format!(". Stopped for {stopped}")),
    }
    note
}

fn them(transfer: &Transfer) -> &'static str {
    let is_one = transfer.pcs.iter().all(|progress| progress.of_files <= 1);
    if is_one { "it" } else { "them" }
}

/// The start of a sentence in the middle of one.
fn lowered(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| first.to_lowercase().chain(letters).collect())
}

pub fn rows(transfer: &Transfer, names: Names) -> Vec<TransferRow> {
    let row = |progress: &Progress| TransferRow {
        name: names(&progress.pc).into(),
        note: state_in_words(progress, transfer).into(),
        share: share(progress),
        step: match progress.state {
            TransferState::Queued | TransferState::Away => TransferStep::Waiting,
            TransferState::Running => TransferStep::Moving,
            _ if has_trouble(progress) => TransferStep::Trouble,
            TransferState::Stopped => TransferStep::Stopped,
            _ => TransferStep::Done,
        },
        can_stop: !progress.state.is_over(),
        can_retry: progress.can_retry,
    };
    transfer.pcs.iter().map(row).collect()
}

fn state_in_words(progress: &Progress, transfer: &Transfer) -> String {
    let Progress { files, kept, of_files, of_bytes, problems, .. } = progress;
    let so_far = || match files + kept {
        0 => String::new(),
        there => format!(" {there} of {of_files} files are there."),
    };
    match &progress.state {
        TransferState::Queued => "Waiting for its turn".into(),
        TransferState::Away => {
            format!("Goes on when the PC is connected and someone is signed in.{}", so_far())
        }
        TransferState::Running => {
            let percent = (share(progress) * 100.0) as u32;
            match of_files {
                0 | 1 => format!("{percent}% of {}", amount(*of_bytes)),
                _ => format!("{} of {of_files} files, {percent}%", files + kept),
            }
        }
        TransferState::Stopped => match of_files {
            0 | 1 => "Stopped".into(),
            _ => format!("Stopped after {} of {of_files} files", files + kept),
        },
        TransferState::Failed(reason) => capital(reason),
        TransferState::Done => match problems.first() {
            Some(FileProblem { file, reason }) => {
                let others = first_of(file, problems.len());
                match of_files {
                    0 | 1 => format!("{others}: {reason}"),
                    _ => format!("{} of {of_files} files. {others}: {reason}", files + kept),
                }
            }
            None if *kept == *of_files && *kept > 0 => {
                if *kept == 1 {
                    "Had it already".into()
                } else {
                    "Had them already".into()
                }
            }
            None if *kept > 0 => format!("{of_files} files, {kept} of them were there already"),
            None => match (transfer.direction, of_files) {
                (Direction::ToStudents, 0 | 1) => "Has it".into(),
                (Direction::ToStudents, all) => format!("Has all {all} files"),
                (Direction::FromStudents, 1) => format!("1 file, {}", amount(*of_bytes)),
                (Direction::FromStudents, all) => format!("{all} files, {}", amount(*of_bytes)),
            },
        },
    }
}

/// What there is to say when a transfer is over. Nothing if someone stopped it.
pub fn outcome(transfer: &Transfer, names: Names) -> String {
    let title = &transfer.title;
    let trouble: Vec<(String, String)> = transfer
        .pcs
        .iter()
        .filter_map(|progress| {
            let reason = match (&progress.state, progress.problems.first()) {
                (TransferState::Failed(reason), _) => reason.clone(),
                (TransferState::Done, Some(FileProblem { file, reason })) => {
                    format!("{file}: {reason}")
                }
                _ => return None,
            };
            Some((names(&progress.pc), reason))
        })
        .collect();
    if !trouble.is_empty() {
        return format!("{title}. {}", not_done(&trouble));
    }
    if transfer.pcs.iter().any(|progress| progress.state == TransferState::Stopped) {
        return String::new();
    }
    let files: usize = transfer.pcs.iter().map(|progress| progress.files).sum();
    match (transfer.direction, transfer.pcs.as_slice()) {
        (Direction::ToStudents, [only]) => format!("{} has {title} now", names(&only.pc)),
        (Direction::ToStudents, all) => format!("All {} students have {title} now", all.len()),
        (Direction::FromStudents, _) if files == 1 => format!("Collected {title}"),
        (Direction::FromStudents, [only]) => {
            format!("Collected {files} files from {}", names(&only.pc))
        }
        (Direction::FromStudents, all) => {
            format!("Collected {files} files from {} students", all.len())
        }
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use rw_proto::files::{Folder, Location};

    use super::*;

    fn names(pc: &PublicKey) -> String {
        ["Amira", "Ben", "Chloé", "Dev"][pc.0[0] as usize].to_owned()
    }

    fn view(transfer: &Transfer, names: Names) -> TransferView {
        super::view(transfer, names, Path::new(r"C:\Users\okonkwo\Documents"))
    }

    fn progress(pc: u8, state: TransferState, files: usize, of_files: usize) -> Progress {
        let is_over = state.is_over();
        Progress {
            pc: PublicKey([pc; 32]),
            can_retry: is_over && state != TransferState::Done,
            state,
            files,
            kept: 0,
            of_files,
            bytes: files as u64 * 1024,
            of_bytes: of_files as u64 * 1024,
            problems: Vec::new(),
        }
    }

    fn transfer(direction: Direction, title: &str, pcs: Vec<Progress>) -> Transfer {
        let collects = direction == Direction::FromStudents;
        Transfer {
            id: TransferId(0xFFFF_FFFF_0000_0001),
            direction,
            title: title.into(),
            place: Location { folder: Folder::Documents, below: "Homework".into() },
            folder: collects.then(|| r"D:\Collected".into()),
            started: Timestamp::UNIX_EPOCH,
            pcs,
        }
    }

    fn problem(file: &str, reason: &str) -> FileProblem {
        FileProblem { file: file.into(), reason: reason.into() }
    }

    #[test]
    fn a_number_survives_the_way_through_the_window() {
        let id = TransferId(0xFFFF_FFFF_0000_0001);
        assert_eq!(id_of(&text_of(id)), Some(id));
        assert_eq!(id_of(""), None);
    }

    #[test]
    fn a_hand_out_is_told_from_beginning_to_end() {
        use TransferState::{Away, Done, Failed, Queued, Running};
        let mut half = progress(1, Running, 1, 4);
        half.bytes += 512;
        let going = transfer(
            Direction::ToStudents,
            "Plan.docx and 3 more",
            vec![progress(0, Done, 4, 4), half, progress(2, Away, 2, 4), progress(3, Queued, 0, 4)],
        );
        let shown = view(&going, &names);
        assert_eq!(shown.heading, "Handing out Plan.docx and 3 more");
        assert_eq!(shown.place, r"Into Documents\Homework");
        assert_eq!(shown.note, "1 of 4 students have them");
        assert!(shown.going && !shown.warns && !shown.can_retry);
        assert!((shown.share - (1.0 + 0.375 + 0.5) / 4.0).abs() < 0.001);
        let said = rows(&going, &names);
        let notes: Vec<&str> = said.iter().map(|row| row.note.as_str()).collect();
        assert_eq!(
            notes,
            [
                "Has all 4 files",
                "1 of 4 files, 37%",
                "Goes on when the PC is connected and someone is signed in. 2 of 4 files are there.",
                "Waiting for its turn",
            ]
        );
        assert_eq!(said[1].step, TransferStep::Moving);
        assert!(said[3].can_stop && !said[0].can_stop);

        let full = "there is no room left here";
        let mut some = progress(1, Done, 3, 4);
        some.problems = vec![problem("Film.mp4", "it is open")];
        some.can_retry = true;
        let over = transfer(
            Direction::ToStudents,
            "Plan.docx and 3 more",
            vec![progress(0, Done, 4, 4), some, progress(2, Failed(full.into()), 0, 4)],
        );
        let shown = view(&over, &names);
        assert_eq!(shown.heading, "Handed out Plan.docx and 3 more");
        assert_eq!(shown.note, "1 of 3 students have them. 2 need a look");
        assert!(shown.warns && shown.can_retry && !shown.going);
        let said = rows(&over, &names);
        assert_eq!(said[1].note, "3 of 4 files. Film.mp4: it is open");
        assert_eq!(said[2].note, "There is no room left here");
        assert!(said[2].can_retry && said[2].step == TransferStep::Trouble);
        assert_eq!(
            outcome(&over, &names),
            "Plan.docx and 3 more. It didn't work for 2 PCs. The first reason: Film.mp4: it is open"
        );
    }

    #[test]
    fn one_student_and_one_file_read_naturally() {
        use TransferState::{Done, Running, Stopped};
        let one = |state, files| {
            transfer(Direction::ToStudents, "Plan.docx", vec![progress(1, state, files, 1)])
        };
        assert_eq!(view(&one(Running, 0), &names).note, "Ben: 0% of 1.0 KB");
        assert_eq!(view(&one(Done, 1), &names).note, "Ben: has it");
        assert_eq!(outcome(&one(Done, 1), &names), "Ben has Plan.docx now");
        assert_eq!(view(&one(Stopped, 0), &names).note, "Ben: stopped");
        assert_eq!(outcome(&one(Stopped, 0), &names), "");
        let mut kept = one(Done, 0);
        kept.pcs[0].kept = 1;
        assert_eq!(rows(&kept, &names)[0].note, "Had it already");
        let all = vec![progress(0, Done, 1, 1), progress(1, Done, 1, 1)];
        let all = transfer(Direction::ToStudents, "Plan.docx", all);
        assert_eq!(view(&all, &names).note, "All 2 students have it");
        assert_eq!(outcome(&all, &names), "All 2 students have Plan.docx now");
    }

    #[test]
    fn collecting_says_where_the_files_are() {
        use TransferState::{Done, Running, Stopped};
        let going = vec![progress(0, Done, 3, 3), progress(1, Running, 0, 1)];
        let going = transfer(Direction::FromStudents, "Essay.txt and 3 more", going);
        let shown = view(&going, &names);
        assert_eq!(shown.place, r"From Documents\Homework into D:\Collected");
        let mut own = going.clone();
        own.folder = Some(r"C:\Users\okonkwo\Documents\Collected files\Today".into());
        let place = r"From Documents\Homework into Documents\Collected files\Today";
        assert_eq!(view(&own, &names).place, place);
        assert_eq!(shown.note, "From 1 of 2 students so far");
        assert_eq!(rows(&going, &names)[0].note, "3 files, 3.0 KB");
        let over = vec![progress(0, Done, 3, 3), progress(1, Done, 1, 1)];
        let over = transfer(Direction::FromStudents, "Essay.txt and 3 more", over);
        assert_eq!(view(&over, &names).note, "From all 2 students");
        assert_eq!(outcome(&over, &names), "Collected 4 files from 2 students");
        let over = vec![progress(0, Done, 3, 3), progress(1, Stopped, 0, 1)];
        let over = transfer(Direction::FromStudents, "Essay.txt and 3 more", over);
        assert_eq!(view(&over, &names).note, "From 1 of 2 students. Stopped for 1");
    }

    #[test]
    fn empty_files_count_as_well() {
        let mut progress = progress(0, TransferState::Running, 1, 2);
        (progress.bytes, progress.of_bytes) = (0, 0);
        assert_eq!(share(&progress), 0.5);
        progress.of_files = 0;
        assert_eq!(share(&progress), 0.0);
    }
}
