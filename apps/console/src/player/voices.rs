//! Lets a recorded conversation be heard, and shows how loud both sides were.

use std::{
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant},
};

use rw_media::voice::{LENGTH, Moment, Open, RATE, SAMPLES, SILENCE, SoundError, Speaker, level};
use rw_record::{FilmError, FilmFile, Pair, Sound};

use super::reel::{Contents, News, Wish};

/// Into how many bars the whole conversation is divided.
pub const BARS: usize = 160;
/// Anything louder than this is taken for speaking.
const SPEAKING: u8 = 20;
/// The first sound of a word is soft, so speaking begins this many milliseconds earlier.
const LEAD: u64 = 200;
/// How far the sound may be from where the window is, in milliseconds. The loudspeakers
/// want to have a little of it beforehand.
const TOLERANCE: u64 = 300;
/// How long to wait before trying the loudspeakers again.
const RETRY: Duration = Duration::from_secs(1);
/// So many moments are read at once to look at them.
const STEP: usize = 256;

/// How loud the teacher and the student were in each part, from 0 to 1.
pub type Waves = [Vec<f32>; 2];

/// Looks through the whole conversation: how loud it is, and when somebody speaks.
pub fn look_through(sound: &mut Sound<FilmFile>) -> Result<Contents, FilmError> {
    let mut waves: Waves = [vec![0.0; BARS], vec![0.0; BARS]];
    // Its beginning is there in any case.
    let mut times = vec![0];
    let all = sound.pairs();
    let mut at = 0;
    while at < all {
        let next = sound.read(at, STEP * SAMPLES)?;
        if next.is_empty() {
            break;
        }
        for pairs in next.chunks(SAMPLES) {
            let bar = (u128::from(at) * BARS as u128 / u128::from(all)) as usize;
            let loud = [0, 1].map(|side| level(&side_of(pairs, side)));
            for (wave, loud) in waves.iter_mut().zip(loud) {
                if let Some(bar) = wave.get_mut(bar) {
                    *bar = bar.max(f32::from(loud) / 100.0);
                }
            }
            if loud.iter().any(|loud| *loud > SPEAKING) {
                let time = (at * 1000 / u64::from(RATE)).saturating_sub(LEAD);
                if times.last().is_none_or(|last| *last < time) {
                    times.push(time);
                }
            }
            at += pairs.len() as u64;
        }
    }
    Ok(Contents {
        times: if all == 0 { Vec::new() } else { times },
        length: sound.length(),
        began: None,
        title: sound.title().to_owned(),
        waves: Some(waves),
    })
}

fn side_of(pairs: &[Pair], side: usize) -> Moment {
    let mut moment = SILENCE;
    moment.iter_mut().zip(pairs).for_each(|(sample, pair)| *sample = pair[side]);
    moment
}

fn both_of(pairs: &[Pair]) -> Moment {
    let mut moment = SILENCE;
    let mixed = pairs.iter().map(|[one, other]| one.saturating_add(*other));
    moment.iter_mut().zip(mixed).for_each(|(sample, both)| *sample = both);
    moment
}

/// Plays whatever the window wishes until it is closed.
pub fn play(
    sound: &mut Sound<FilmFile>,
    open: &Open<dyn Speaker>,
    inbox: &Receiver<Wish>,
    tell: &dyn Fn(News),
) {
    let mut speaker: Option<Box<dyn Speaker>> = None;
    let mut tried: Option<Instant> = None;
    let mut is_playing = false;
    let mut next = 0;
    let (mut told_silence, mut told_damage) = (false, false);
    let mut fail = |error: &SoundError| {
        tracing::info!(%error, "a recorded conversation can't be heard");
        let is_news = *error != SoundError::Moved && !std::mem::replace(&mut told_silence, true);
        if is_news {
            tell(News::Silent(error.to_string()));
        }
    };
    loop {
        // Only the latest wish counts.
        let mut wish = None;
        loop {
            let one = if is_playing || wish.is_some() {
                inbox.try_recv()
            } else {
                // The loudspeakers are only taken while there is something to hear.
                speaker = None;
                inbox.recv().map_err(|_| TryRecvError::Disconnected)
            };
            match one {
                Ok(Wish::Hear(at)) => {
                    wish = Some(at);
                    is_playing = at.is_some();
                }
                Ok(_) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if let Some(Some(at)) = wish {
            let far = TOLERANCE * u64::from(RATE) / 1000;
            let due = at * u64::from(RATE) / 1000;
            if speaker.is_none() || due.abs_diff(next) > far {
                next = due;
            }
        }
        if !is_playing {
            continue;
        }
        if speaker.is_none() && tried.is_none_or(|tried| tried.elapsed() >= RETRY) {
            tried = Some(Instant::now());
            match open() {
                Ok(opened) => speaker = Some(opened),
                Err(error) => fail(&error),
            }
        }
        let Some(playing) = &mut speaker else {
            // The place in the window goes on without any sound.
            std::thread::sleep(LENGTH);
            continue;
        };
        let moment = match sound.read(next, SAMPLES) {
            Ok(pairs) => both_of(&pairs),
            Err(error) => {
                tracing::warn!(%error, "a part of a conversation can't be read");
                if !std::mem::replace(&mut told_damage, true) {
                    tell(News::Damaged);
                }
                SILENCE
            }
        };
        next += SAMPLES as u64;
        if let Err(error) = playing.play(&moment) {
            fail(&error);
            // One try right away: often there is another device already.
            (speaker, tried) = (None, None);
        }
    }
}
