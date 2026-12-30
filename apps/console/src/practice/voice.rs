//! The voices of the practice class. Nobody real is behind them: a student hums a few
//! notes whenever the teacher has said something, as if it were an answer.

use std::{
    f64::consts::TAU,
    sync::{Arc, Mutex, atomic::Ordering},
};

use rw_media::voice::{
    Listener, Microphone, Moment, RATE, SAMPLES, SILENCE, Singer, Speaker, level,
};

use super::screens::{Facts, Random, lock};

/// Anything louder than this is taken for speaking.
const SPEAKING: u8 = 25;
/// How long the teacher has to be quiet before somebody answers. All times here are in
/// moments, of which there are 25 in a second.
const PAUSE: u32 = 15;
/// A student who isn't told anything says something again after a while.
const PATIENCE: u32 = 200;
/// The steps of a scale in which nothing sounds wrong.
const STEPS: [f64; 6] = [1.0, 9.0 / 8.0, 5.0 / 4.0, 3.0 / 2.0, 5.0 / 3.0, 2.0];
/// Nobody says everything equally loudly.
const LOUDEST: f64 = 0.16;

/// What a student makes of the teacher's voice.
#[derive(Clone, Copy, Default)]
pub struct Attention {
    /// The teacher has said something that nobody has answered yet.
    is_asked: bool,
    quiet: u32,
}

impl Attention {
    fn hear(&mut self, moment: &Moment) {
        if level(moment) > SPEAKING {
            *self = Self { is_asked: true, quiet: 0 };
        } else {
            self.quiet = self.quiet.saturating_add(1);
        }
    }

    fn wants_answer(&mut self) -> bool {
        let is_due = self.is_asked && self.quiet >= PAUSE;
        if is_due {
            self.is_asked = false;
        }
        is_due
    }
}

pub fn speaker(facts: &Arc<Facts>) -> Box<dyn Speaker> {
    let (loud, heard) = (Arc::clone(facts), Arc::clone(facts));
    let volume = move || loud.volume.load(Ordering::Relaxed);
    Box::new(Listener::new(volume, move |moment| lock(&heard.attention).hear(moment)))
}

pub fn microphone(facts: &Arc<Facts>, seat: usize) -> Box<dyn Microphone> {
    let facts = Arc::clone(facts);
    let mut hum = Hum::new(seat);
    Box::new(Singer::new(move || hum.go_on(&facts.attention)))
}

#[derive(Clone, Copy)]
struct Note {
    hertz: f64,
    moments: u32,
    volume: f64,
}

/// Somebody who hums.
struct Hum {
    /// Everyone has a voice of their own.
    base: f64,
    random: Random,
    /// What comes next, the last first.
    phrase: Vec<Note>,
    /// Moments since the current note began, or since the last one ended.
    at: u32,
    /// How far each part of the sound has turned.
    turns: [f64; 3],
}

impl Hum {
    fn new(seat: usize) -> Self {
        let mut random = Random(seat as u64 + 100);
        let base = 170.0 + (random.next() % 110) as f64;
        let at = PATIENCE - PAUSE;
        Self { base, random, phrase: Vec::new(), at, turns: [0.0; 3] }
    }

    fn go_on(&mut self, attention: &Mutex<Attention>) -> Moment {
        let Some(note) = self.phrase.last().copied() else {
            self.at += 1;
            if lock(attention).wants_answer() || self.at >= PATIENCE {
                self.think_of_something();
            }
            return SILENCE;
        };
        let begins = self.at == 0;
        self.at += 1;
        let ends = self.at == note.moments;
        if ends {
            self.phrase.pop();
            self.at = 0;
        }
        self.hum(note, begins, ends)
    }

    fn think_of_something(&mut self) {
        self.at = 0;
        let count = 3 + self.random.next() % 4;
        for _ in 0..count {
            let step = STEPS[(self.random.next() % STEPS.len() as u64) as usize];
            let moments = 4 + (self.random.next() % 5) as u32;
            let volume = LOUDEST / (1 + self.random.next() % 5) as f64;
            self.phrase.push(Note { hertz: self.base * step, moments, volume });
        }
    }

    /// Part of a note, which swells at its beginning and fades at its end.
    fn hum(&mut self, note: Note, begins: bool, ends: bool) -> Moment {
        std::array::from_fn(|sample| {
            let along = sample as f64 / SAMPLES as f64;
            let swell = match (begins, ends) {
                (true, _) => along,
                (_, true) => 1.0 - along,
                _ => 1.0,
            };
            let mut sound = 0.0;
            for (turn, (times, share)) in
                self.turns.iter_mut().zip([(1.0, 1.0), (2.0, 0.4), (3.0, 0.15)])
            {
                *turn = (*turn + note.hertz * times * TAU / f64::from(RATE)) % TAU;
                sound += turn.sin() * share;
            }
            (sound * swell * note.volume * f64::from(i16::MAX)) as i16
        })
    }
}

#[cfg(test)]
mod tests {
    use rw_media::voice::Tone;

    use super::*;

    #[test]
    fn a_student_answers_when_the_teacher_has_finished() {
        let attention = Mutex::<Attention>::default();
        let mut hum = Hum::new(4);
        // They say something first, so that the teacher knows they are there.
        let begins = (0..PATIENCE).find(|_| hum.go_on(&attention) != SILENCE);
        assert!(begins.is_some_and(|begins| begins <= PAUSE), "{begins:?}");
        while !hum.phrase.is_empty() {
            assert!(level(&hum.go_on(&attention)) > SPEAKING);
        }

        let mut both = |teacher: &Moment| {
            lock(&attention).hear(teacher);
            hum.go_on(&attention) != SILENCE
        };
        for at in 0..50 {
            assert!(!both(&Tone::moment(150, at, 0.2)), "nobody interrupts");
        }
        let answer = (0..PATIENCE).find(|_| both(&SILENCE)).unwrap();
        assert!((PAUSE - 1..=PAUSE + 1).contains(&answer), "after {answer}");
        // One answer is enough.
        while both(&SILENCE) {}
        assert!(!(0..50).any(|_| both(&SILENCE)));
    }
}
