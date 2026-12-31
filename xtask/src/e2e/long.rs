//! A lesson that goes on for hours, to find what slowly fills up or wears out.

use std::{
    path::Path,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use anyhow::ensure;
use rw_proto::{Hold, MessageId, PublicKey, WallOptions};
use rw_win::usage;

use super::{Student, Teacher, megabytes, move_files, recover, seconds};

/// Everything is in place and has been used once by then.
const WARM: u64 = 10;
/// Every so many minutes, a film goes to everyone and back.
const FILMS: u64 = 5;
/// Every so many minutes, some PCs lose their power.
const LOSSES: u64 = 9;
/// Every so many minutes, nobody looks at the pictures for a while.
const PAUSES: u64 = 7;
/// So much more than after the beginning may be in use at the end.
const MEMORY: u64 = 10 * 1024 * 1024;
const HANDLES: u32 = 60;

/// What one program holds on to.
#[derive(Clone, Copy, Default)]
struct Held {
    memory: u64,
    handles: u32,
}

impl Held {
    fn most(self, other: Self) -> Self {
        Self { memory: self.memory.max(other.memory), handles: self.handles.max(other.handles) }
    }

    fn in_words(self) -> String {
        format!("{}, {} handles", megabytes(self.memory), self.handles)
    }
}

/// What the console holds on to, and the most that a student does.
fn held(students: &[Student]) -> anyhow::Result<[Held; 2]> {
    let console = Held { memory: usage::own()?.memory, handles: usage::own_handles()? };
    let mut most = Held::default();
    for Student { process, .. } in students {
        let memory = usage::of(process)?.memory;
        most = most.most(Held { memory, handles: usage::handles_of(process)? });
    }
    Ok([console, most])
}

/// One minute after the other, with everything that happens in a lesson.
pub async fn lesson(
    minutes: u64,
    (teacher, everyone, wall): (&mut Teacher, &[PublicKey], WallOptions),
    students: &mut [Student],
    (program, folder): (&Path, &Path),
    note: &mut impl FnMut(&str, String),
) -> anyhow::Result<()> {
    let everything = Hold { lock_input: true, eyes_up: Some("Look at me".into()) };
    let (began, count) = (Instant::now(), students.len());
    let (mut early, mut late) = ([Held::default(); 2], [Held::default(); 2]);
    let (mut locked, mut slowest) = (Vec::new(), f64::MAX);
    let (mut films, mut lost, ended) = (0, 0, teacher.ended);
    // The last minutes are like those after the beginning.
    let warm = WARM.min(minutes / 4).max(1);
    for minute in 1..=minutes {
        let end = began + Duration::from_secs(minute * 60);
        locked.push(teacher.hold(everyone, everything.clone()).await?);
        teacher.hold(everyone, Hold::default()).await?;
        teacher.ask(everyone, MessageId(1_000_000 + minute)).await?;
        if minute % FILMS == 0 {
            move_files(teacher, everyone, folder, &mut |_, _| ()).await?;
            films += 1;
        }
        if minute % LOSSES == 0 {
            recover(teacher, students, program, folder, &mut |_, _| ()).await?;
            lost += count.div_ceil(10);
        }
        let looks = minute % PAUSES != 0;
        for pc in everyone {
            teacher.handle.set_wall(pc, looks.then_some(wall));
        }
        let (since, before) = (Instant::now(), teacher.arrived.load(Ordering::Relaxed));
        while Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(250)).await;
            drop(teacher.pictures.take());
        }
        let time = since.elapsed().as_secs_f64();
        let pictures = teacher.arrived.load(Ordering::Relaxed) - before;
        // After a long film, too little of the minute is left to say anything.
        if looks && time > 20.0 {
            slowest = slowest.min(pictures as f64 / time / count as f64);
        }
        teacher.until("everyone is still there", |t, _| t.online().len() == count).await?;
        let now = held(students)?;
        if minute.is_multiple_of(10) || minute == minutes {
            let [console, student] = now.map(Held::in_words);
            println!("after {minute} minutes: console {console}; one student {student}");
        }
        if (warm..warm * 2).contains(&minute) {
            early = [early[0].most(now[0]), early[1].most(now[1])];
        } else if minute > minutes - warm {
            late = [late[0].most(now[0]), late[1].most(now[1])];
        }
    }
    let middle = |times: &[Duration]| {
        let mut times = times.to_vec();
        times.sort();
        times[times.len() / 2]
    };
    let few = locked.len().min(warm as usize * 2);
    let (first, last) = (middle(&locked[..few]), middle(&locked[locked.len() - few..]));
    let worst = locked.iter().max().copied().unwrap_or_default();
    note("A long lesson", format!("{minutes} minutes"));
    note("Films to everyone and back", format!("{films}"));
    note("PCs that lost their power and came back", format!("{lost}"));
    let ended = teacher.ended - ended - lost;
    note("Other connections that ended", format!("{ended}"));
    note("Pictures from each PC in the slowest minute", format!("{slowest:.2} a second"));
    for (what, early, late) in [
        ("Console core: at the beginning and at the end", early[0], late[0]),
        ("Largest student: at the beginning and at the end", early[1], late[1]),
    ] {
        note(what, format!("{}; {}", early.in_words(), late.in_words()));
    }
    let times = format!("{}; {}; {}", seconds(first), seconds(last), seconds(worst));
    note("Everyone locked: at first, at last, at worst", times);
    for (who, early, late) in [("console", early[0], late[0]), ("a student", early[1], late[1])] {
        ensure!(late.memory <= early.memory + MEMORY, "{who} uses more and more memory");
        ensure!(late.handles <= early.handles + HANDLES, "{who} uses more and more handles");
    }
    ensure!(ended == 0, "connections ended by themselves");
    ensure!(slowest > 0.8, "pictures arrived too slowly");
    ensure!(last < first * 3 + Duration::from_millis(50), "locking became slower");
    Ok(())
}
