//! What applies on the PCs and what was tried there, put into words.

use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use rw_policy::limits::time_in_words;
use rw_proto::{Blocked, RulesState};

use crate::room::clock;

/// For this long, a desk says what its student tried.
const FRESH: SignedDuration = SignedDuration::from_secs(60);
/// And for this long, the student is listed among those who need the teacher.
const LISTED: SignedDuration = SignedDuration::from_mins(4);
/// The desk says so when no more than this many minutes are left for today.
const NEARLY_UP: u32 = 5;
/// The most sets of rules that a sentence names.
const MOST_NAMED: usize = 3;

/// What one PC has to do with rules, as far as this console knows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeskRules {
    /// The PC keeps them while it's away.
    state: RulesState,
    waiting: Option<Waiting>,
    /// The latest thing that the student wasn't let.
    tried: Option<(Blocked, Timestamp)>,
}

/// What a PC that is away hears when it's back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Waiting {
    Use { name: String, until: Option<i64> },
    End,
}

/// The rules of one PC, as they are or will be as soon as it's back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Standing {
    pub name: String,
    pub until: Option<i64>,
    /// The rules that apply again after them.
    pub then: Option<String>,
    pub paused: bool,
    /// They are only meant for certain times, and this isn't one of them.
    pub resting: bool,
    /// The PC is away and still has to hear of them.
    pub later: bool,
}

impl Standing {
    pub fn applies(&self) -> bool {
        !(self.paused || self.resting || self.later)
    }
}

impl DeskRules {
    pub fn heard(&mut self, state: RulesState) {
        if state.rules.is_none() {
            self.tried = None;
        }
        self.state = state;
    }

    pub fn blocked(&mut self, what: Blocked, now: Timestamp) {
        self.tried = Some((what, now));
    }

    pub fn went_away(&mut self) {
        self.tried = None;
    }

    pub fn set_waiting(&mut self, waiting: Option<Waiting>) {
        self.waiting = waiting;
    }

    pub fn standing(&self, is_online: bool, now: Timestamp) -> Option<Standing> {
        let is_over = |until: Option<i64>| until.is_some_and(|until| until <= now.as_second());
        match &self.waiting {
            Some(Waiting::Use { name, until }) if !is_online && !is_over(*until) => {
                let standing =
                    Standing { name: name.clone(), until: *until, ..Standing::default() };
                return Some(Standing { later: true, ..standing });
            }
            Some(Waiting::End) if !is_online => return None,
            _ => {}
        }
        let rules = self.state.rules.as_ref()?;
        let then = rules.then.as_ref().map(|usual| usual.name.clone());
        if is_over(rules.until) {
            // The PC goes by the clock too, even if nobody has heard from it since.
            return then.map(|name| Standing { name, ..Standing::default() });
        }
        Some(Standing {
            name: rules.name.clone(),
            until: rules.until,
            then,
            paused: rules.paused,
            resting: !rules.on && !rules.paused,
            later: false,
        })
    }

    /// How many minutes the student has left today, if that is limited.
    pub fn minutes_left(&self) -> Option<u32> {
        self.state.rules.as_ref()?.minutes_left
    }

    /// Whether what it says about itself changes as time goes by.
    pub fn is_fresh(&self, now: Timestamp) -> bool {
        self.tried_within(LISTED + SignedDuration::from_secs(2), now).is_some()
    }

    fn tried_within(&self, time: SignedDuration, now: Timestamp) -> Option<&(Blocked, Timestamp)> {
        self.tried.as_ref().filter(|(_, at)| now.duration_since(*at) <= time)
    }

    /// One line below the name of a desk whose PC is connected.
    pub fn note(&self, now: Timestamp) -> Option<String> {
        if let Some((what, _)) = self.tried_within(FRESH, now) {
            return Some(tried(what));
        }
        match self.minutes_left()? {
            0 => Some("The time is up".into()),
            minutes @ ..=NEARLY_UP => Some(format!("{} left", time_in_words(minutes))),
            _ => None,
        }
    }

    /// What the student tried a moment ago, and when.
    pub fn try_of_late(&self, now: Timestamp, zone: &TimeZone) -> Option<(Timestamp, String)> {
        let (what, at) = self.tried_within(LISTED, now)?;
        Some((*at, format!("{} at {}", tried(what), clock(*at, zone))))
    }

    /// What this PC couldn't do, each as a sentence.
    pub fn problems(&self) -> &[String] {
        &self.state.problems
    }

    /// What there is to know about them, each with a word for what it is.
    /// Whose rules are in place there.
    pub fn set_by(&self) -> Option<&str> {
        self.state.rules.as_ref().map(|rules| rules.from.as_str())
    }

    pub fn facts(
        &self,
        is_online: bool,
        now: Timestamp,
        zone: &TimeZone,
    ) -> Vec<(&'static str, String)> {
        let mut facts = Vec::new();
        let standing = self.standing(is_online, now);
        let in_place = self.state.rules.as_ref().map(|rules| &rules.name);
        match (standing, in_place) {
            (Some(rules), _) => facts.push(("Rules", in_short(&rules, now, zone))),
            (None, Some(name)) if self.waiting == Some(Waiting::End) => {
                facts.push(("Rules", format!("{name}, until the PC is back")));
            }
            (None, _) => {}
        }
        if is_online {
            facts.extend(self.minutes_left().map(|minutes| match minutes {
                0 => ("Time left", "Nothing for today".to_owned()),
                minutes => ("Time left", time_in_words(minutes)),
            }));
            facts.extend(self.problems().iter().map(|problem| ("Problem", problem.clone())));
        }
        facts
    }
}

/// "Exam until 10:45, then No games", or whatever else there is to say.
fn in_short(rules: &Standing, now: Timestamp, zone: &TimeZone) -> String {
    let Standing { name, until, then, paused, resting, later } = rules;
    if *later {
        return format!("{name}, when the PC is back");
    }
    if *paused {
        return format!("{name}, paused");
    }
    let until = until.map(|until| format!(" until {}", moment(until, now, zone)));
    let then = then.as_ref().map(|then| format!(", then {then}"));
    let resting = resting.then_some(", but not at this time");
    let parts = [until.as_deref(), resting, then.as_deref()];
    parts.into_iter().flatten().fold(name.clone(), |text, part| text + part)
}

/// Such as "10:45" or "midnight", with the date if it isn't within a day.
pub fn moment(at: i64, now: Timestamp, zone: &TimeZone) -> String {
    let Ok(at) = Timestamp::from_second(at) else { return "some day".into() };
    let is_soon = at.duration_since(now) < SignedDuration::from_hours(24);
    match clock(at, zone).as_str() {
        "00:00" if is_soon => "midnight".into(),
        time if is_soon => time.to_owned(),
        _ => at.to_zoned_datetime(zone.clone()).strftime("%-d %b, %H:%M").to_string(),
    }
}

fn tried(what: &Blocked) -> String {
    match what {
        Blocked::Program(name) | Blocked::Site(name) => format!("Tried {name}"),
        Blocked::Word(word) => format!("Tried a page about “{word}”"),
    }
}

/// How things stand with the rules of several PCs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overview {
    /// The name of the rules, or that there are different ones. Empty if there are none.
    pub label: String,
    /// Whether they are paused everywhere.
    pub paused: bool,
    /// The same in a sentence or two.
    pub sentence: String,
    /// The same in a few words.
    pub chip: String,
}

impl Overview {
    /// `None` stands for a PC without rules.
    pub fn new(pcs: &[Option<Standing>], now: Timestamp, zone: &TimeZone) -> Self {
        let mut names: Vec<(&str, usize)> = Vec::new();
        for rules in pcs.iter().flatten() {
            match names.iter_mut().find(|(name, _)| *name == rules.name) {
                Some((_, count)) => *count += 1,
                None => names.push((&rules.name, 1)),
            }
        }
        match names.as_slice() {
            [] => Self::default(),
            [(name, _)] => Self::of_one(name, pcs, now, zone),
            _ => Self::of_several(names, pcs),
        }
    }

    /// Everyone who has rules has the same ones.
    fn of_one(name: &str, pcs: &[Option<Standing>], now: Timestamp, zone: &TimeZone) -> Self {
        let all: Vec<&Standing> = pcs.iter().flatten().collect();
        let here: Vec<&Standing> = all.iter().filter(|rules| !rules.later).copied().collect();
        let (count, total) = (all.len(), pcs.len());
        let is_everyone = count == total;
        let on = if is_everyone { String::new() } else { format!(" on {count} of {total}") };
        let on_pcs = if is_everyone { String::new() } else { format!("{on} PCs") };
        let is = |test: fn(&Standing) -> bool| !here.is_empty() && here.iter().all(|r| test(r));
        let (paused, resting) = (is(|rules| rules.paused), is(|rules| rules.resting));
        let until = same(all.iter().map(|rules| rules.until)).flatten();
        let until = until.map(|at| format!(" until {}", moment(at, now, zone))).unwrap_or_default();
        let then = same(here.iter().map(|rules| rules.then.as_deref())).flatten();

        let mut sentence = match () {
            () if here.is_empty() && count == 1 => {
                format!("“{name}” applies as soon as the PC is back.")
            }
            () if here.is_empty() => format!("“{name}” applies{on_pcs} as soon as they are back."),
            () if paused => format!("“{name}” is paused{on_pcs}."),
            () if resting => {
                format!("“{name}” is in place{on_pcs}, but it isn't meant for this time.")
            }
            () => {
                let then = then.map(|then| format!(", and then “{then}” again"));
                format!("“{name}” applies{on_pcs}{until}{}.", then.unwrap_or_default())
            }
        };
        let resting_here = here.iter().filter(|rules| rules.paused).count();
        if !paused && resting_here > 0 {
            sentence += &format!(" It is paused on {resting_here} of them.");
        }
        match count - here.len() {
            0 => {}
            _ if here.is_empty() => {}
            1 => sentence += " One PC gets it when it's back.",
            later => sentence += &format!(" {later} PCs get it when they are back."),
        }
        Self {
            label: if is_everyone { name.to_owned() } else { format!("{name} ({count})") },
            paused,
            sentence,
            chip: if paused { format!("{name}{on}, paused") } else { format!("{name}{on}{until}") },
        }
    }

    fn of_several(mut names: Vec<(&str, usize)>, pcs: &[Option<Standing>]) -> Self {
        names.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let (named, others) = names.split_at(names.len().min(MOST_NAMED));
        let mut parts: Vec<String> = Vec::new();
        for (name, count) in named {
            parts.push(match (parts.is_empty(), count) {
                (true, 1) => format!("“{name}” applies on 1 PC"),
                (true, count) => format!("“{name}” applies on {count} PCs"),
                (false, count) => format!("“{name}” on {count}"),
            });
        }
        let count_others: usize = others.iter().map(|(_, count)| count).sum();
        if count_others > 0 {
            parts.push(format!("others on {count_others}"));
        }
        let without = match pcs.iter().filter(|rules| rules.is_none()).count() {
            0 => String::new(),
            1 => ". One has no rules".into(),
            count => format!(". {count} have no rules"),
        };
        let last = parts.pop().unwrap_or_default();
        let mut here = pcs.iter().flatten().filter(|rules| !rules.later).peekable();
        Self {
            label: "Different rules".into(),
            paused: here.peek().is_some() && here.all(|rules| rules.paused),
            sentence: format!("{} and {last}{without}.", parts.join(", ")),
            chip: "Different rules".into(),
        }
    }
}

/// What all of these have in common, if they do.
fn same<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}

/// How much time several students have left, given in minutes.
pub fn time_left(minutes: &[u32]) -> String {
    let (Some(least), Some(most)) = (minutes.iter().min(), minutes.iter().max()) else {
        return String::new();
    };
    match (*least, *most) {
        (0, 0) => "The time for today is used up.".into(),
        (0, most) => format!("Between nothing and {} left for today.", time_in_words(most)),
        (least, most) if least == most => format!("{} left for today.", time_in_words(least)),
        (least, most) => {
            format!("Between {} and {} left for today.", time_in_words(least), time_in_words(most))
        }
    }
}

#[cfg(test)]
mod tests {
    use rw_proto::{PublicKey, RulesInPlace, RulesVersion, UsualRules};

    use super::*;

    const ZONE: TimeZone = TimeZone::UTC;

    fn now() -> Timestamp {
        "2026-09-07T10:00:00Z".parse().unwrap()
    }

    fn after(seconds: i64) -> Timestamp {
        now() + SignedDuration::from_secs(seconds)
    }

    fn at(time: &str) -> Option<i64> {
        Some(format!("2026-09-07T{time}:00Z").parse::<Timestamp>().unwrap().as_second())
    }

    fn version(id: u64) -> RulesVersion {
        RulesVersion { library: PublicKey([1; 32]), id, edition: 1 }
    }

    fn in_place(name: &str) -> RulesInPlace {
        RulesInPlace {
            version: version(1),
            name: name.into(),
            from: "Ms Okonkwo".into(),
            until: None,
            then: None,
            paused: false,
            on: true,
            minutes_left: None,
        }
    }

    fn state(rules: RulesInPlace) -> RulesState {
        RulesState { rules: Some(rules), problems: Vec::new() }
    }

    fn desk(rules: RulesInPlace) -> DeskRules {
        DeskRules { state: state(rules), ..DeskRules::default() }
    }

    fn standing(name: &str) -> Standing {
        Standing { name: name.into(), ..Standing::default() }
    }

    fn rules_fact(desk: &DeskRules, is_online: bool) -> Option<String> {
        let facts = desk.facts(is_online, now(), &ZONE);
        facts.into_iter().find(|(label, _)| *label == "Rules").map(|(_, value)| value)
    }

    #[test]
    fn a_moment_is_told_without_the_date_if_it_is_soon() {
        for (time, expected) in [
            ("2026-09-07T10:45:00Z", "10:45"),
            ("2026-09-08T00:00:00Z", "midnight"),
            ("2026-09-08T01:30:00Z", "01:30"),
            ("2026-09-08T10:45:00Z", "8 Sep, 10:45"),
            ("2026-09-09T00:00:00Z", "9 Sep, 00:00"),
        ] {
            let at = time.parse::<Timestamp>().unwrap().as_second();
            assert_eq!(moment(at, now(), &ZONE), expected);
        }
        assert_eq!(moment(i64::MAX, now(), &ZONE), "some day");
    }

    #[test]
    fn a_try_is_told_for_a_while() {
        let mut desk = desk(in_place("Exam"));
        assert_eq!((desk.note(now()), desk.is_fresh(now())), (None, false));
        desk.blocked(Blocked::Program("Star Hopper".into()), now());
        assert_eq!(desk.note(after(60)).as_deref(), Some("Tried Star Hopper"));
        assert_eq!(desk.note(after(61)), None);
        let listed = desk.try_of_late(after(200), &ZONE);
        assert_eq!(listed, Some((now(), "Tried Star Hopper at 10:00".into())));
        assert_eq!(desk.try_of_late(after(241), &ZONE), None);
        // The board has to be drawn once more to take it away.
        assert!(desk.is_fresh(after(241)) && !desk.is_fresh(after(243)));

        desk.blocked(Blocked::Site("starhopper.example".into()), after(300));
        assert_eq!(desk.note(after(300)).as_deref(), Some("Tried starhopper.example"));
        desk.blocked(Blocked::Word("games".into()), after(310));
        assert_eq!(desk.note(after(310)).as_deref(), Some("Tried a page about “games”"));

        // It is over as soon as the rules are, or if the PC goes away.
        let mut gone = desk.clone();
        gone.went_away();
        assert_eq!(gone.note(after(310)), None);
        desk.heard(RulesState::default());
        assert_eq!((desk.note(after(310)), desk.try_of_late(after(310), &ZONE)), (None, None));
    }

    #[test]
    fn a_desk_says_when_time_runs_out() {
        let left = |minutes| {
            let desk = desk(RulesInPlace { minutes_left: Some(minutes), ..in_place("One hour") });
            let facts = desk.facts(true, now(), &ZONE);
            let fact = facts.into_iter().find(|(label, _)| *label == "Time left");
            (desk.note(now()).unwrap_or_default(), fact.unwrap().1)
        };
        assert_eq!(left(75), (String::new(), "1 hour 15 minutes".into()));
        assert_eq!(left(6), (String::new(), "6 minutes".into()));
        assert_eq!(left(5), ("5 minutes left".into(), "5 minutes".into()));
        assert_eq!(left(1), ("1 minute left".into(), "1 minute".into()));
        assert_eq!(left(0), ("The time is up".into(), "Nothing for today".into()));
    }

    #[test]
    fn the_rules_of_a_pc_fit_on_a_line() {
        let usual = UsualRules { version: version(2), name: "No games".into() };
        let exam = RulesInPlace { until: at("10:45"), ..in_place("Exam") };
        let covered = RulesInPlace { then: Some(usual), ..exam.clone() };
        for (rules, expected) in [
            (in_place("Exam"), "Exam"),
            (exam.clone(), "Exam until 10:45"),
            (covered.clone(), "Exam until 10:45, then No games"),
            (RulesInPlace { paused: true, on: false, ..exam.clone() }, "Exam, paused"),
            (RulesInPlace { on: false, ..in_place("Mornings") }, "Mornings, but not at this time"),
            // Nobody has heard from the PC since, but it can tell the time too.
            (RulesInPlace { until: at("09:59"), ..covered }, "No games"),
        ] {
            assert_eq!(rules_fact(&desk(rules), true).as_deref(), Some(expected));
        }
        assert_eq!(
            rules_fact(&desk(RulesInPlace { until: at("10:00"), ..exam }), true),
            None,
            "they are over"
        );
        assert_eq!(rules_fact(&DeskRules::default(), true), None);
    }

    #[test]
    fn a_pc_that_is_away_hears_of_it_later() {
        let mut desk = desk(in_place("Quiet"));
        assert_eq!(rules_fact(&desk, false).as_deref(), Some("Quiet"));
        desk.set_waiting(Some(Waiting::Use { name: "Exam".into(), until: at("10:45") }));
        assert_eq!(rules_fact(&desk, false).as_deref(), Some("Exam, when the PC is back"));
        assert_eq!(
            desk.standing(false, now()),
            Some(Standing { until: at("10:45"), later: true, ..standing("Exam") })
        );
        // It hears of it at once when it's back, so only its own word counts then.
        assert_eq!(desk.standing(true, now()), Some(standing("Quiet")));
        // By then, the exam is over.
        assert_eq!(desk.standing(false, after(3600)), Some(standing("Quiet")));

        desk.set_waiting(Some(Waiting::End));
        assert_eq!(desk.standing(false, now()), None);
        assert_eq!(rules_fact(&desk, false).as_deref(), Some("Quiet, until the PC is back"));
        desk.heard(RulesState::default());
        assert_eq!(rules_fact(&desk, false), None);
    }

    #[test]
    fn problems_are_among_the_facts() {
        let mut desk = desk(in_place("Exam"));
        let problem = "The internet could not be switched off: access is denied.";
        desk.state.problems.push(problem.into());
        assert!(desk.facts(true, now(), &ZONE).contains(&("Problem", problem.into())));
        // Nobody knows how things are on a PC that is away.
        assert_eq!(desk.facts(false, now(), &ZONE).len(), 1);
    }

    fn overview(pcs: &[(usize, Option<Standing>)]) -> Overview {
        let pcs = pcs.iter().flat_map(|(count, rules)| std::iter::repeat_n(rules.clone(), *count));
        Overview::new(&pcs.collect::<Vec<_>>(), now(), &ZONE)
    }

    #[test]
    fn nobody_with_rules_is_nothing_to_talk_about() {
        assert_eq!(overview(&[]), Overview::default());
        assert_eq!(overview(&[(24, None)]), Overview::default());
    }

    #[test]
    fn a_class_with_the_same_rules_is_told_in_a_sentence() {
        let exam = Standing { until: at("10:45"), ..standing("Exam") };
        let then = Standing { then: Some("No games".into()), ..exam.clone() };
        let paused = Standing { paused: true, ..standing("Exam") };
        let resting = Standing { resting: true, ..standing("Mornings") };
        let later = Standing { later: true, ..exam.clone() };
        for (pcs, label, sentence, chip) in [
            (vec![(24, Some(standing("Quiet")))], "Quiet", "“Quiet” applies.", "Quiet"),
            (
                vec![(24, Some(exam.clone()))],
                "Exam",
                "“Exam” applies until 10:45.",
                "Exam until 10:45",
            ),
            (
                vec![(24, Some(then))],
                "Exam",
                "“Exam” applies until 10:45, and then “No games” again.",
                "Exam until 10:45",
            ),
            (
                vec![(3, Some(exam.clone())), (21, None)],
                "Exam (3)",
                "“Exam” applies on 3 of 24 PCs until 10:45.",
                "Exam on 3 of 24 until 10:45",
            ),
            (vec![(2, Some(paused.clone()))], "Exam", "“Exam” is paused.", "Exam, paused"),
            (
                vec![(20, Some(standing("Exam"))), (4, Some(paused))],
                "Exam",
                "“Exam” applies. It is paused on 4 of them.",
                "Exam",
            ),
            (
                vec![(1, Some(resting))],
                "Mornings",
                "“Mornings” is in place, but it isn't meant for this time.",
                "Mornings",
            ),
            (
                vec![(22, Some(exam.clone())), (2, Some(later.clone()))],
                "Exam",
                "“Exam” applies until 10:45. 2 PCs get it when they are back.",
                "Exam until 10:45",
            ),
            (
                vec![(23, Some(exam)), (1, Some(later.clone()))],
                "Exam",
                "“Exam” applies until 10:45. One PC gets it when it's back.",
                "Exam until 10:45",
            ),
            (
                vec![(1, Some(later.clone()))],
                "Exam",
                "“Exam” applies as soon as the PC is back.",
                "Exam until 10:45",
            ),
            (
                vec![(2, Some(later)), (1, None)],
                "Exam (2)",
                "“Exam” applies on 2 of 3 PCs as soon as they are back.",
                "Exam on 2 of 3 until 10:45",
            ),
        ] {
            let overview = overview(&pcs);
            assert_eq!((overview.label.as_str(), overview.chip.as_str()), (label, chip));
            assert_eq!(overview.sentence, sentence);
            assert_eq!(overview.paused, sentence.contains("is paused."), "{sentence}");
        }
    }

    #[test]
    fn different_rules_are_counted() {
        let of = |name| Some(standing(name));
        let mixed = overview(&[(10, of("No games")), (12, of("Exam")), (2, None)]);
        assert_eq!(
            (mixed.label.as_str(), mixed.chip.as_str()),
            ("Different rules", "Different rules")
        );
        assert_eq!(
            mixed.sentence,
            "“Exam” applies on 12 PCs and “No games” on 10. 2 have no rules."
        );
        let many =
            [(1, of("A")), (4, of("B")), (3, of("C")), (2, of("D")), (1, of("E")), (1, None)];
        assert_eq!(
            overview(&many).sentence,
            "“B” applies on 4 PCs, “C” on 3, “D” on 2 and others on 2. One has no rules."
        );
        assert_eq!(
            overview(&[(1, of("A")), (1, of("B"))]).sentence,
            "“A” applies on 1 PC and “B” on 1."
        );
        let paused = |name| Some(Standing { paused: true, ..standing(name) });
        assert!(overview(&[(1, paused("A")), (1, paused("B")), (1, None)]).paused);
        assert!(!overview(&[(1, paused("A")), (1, of("B"))]).paused);
    }

    #[test]
    fn the_time_of_several_students_is_a_range() {
        for (minutes, expected) in [
            (&[][..], ""),
            (&[0, 0], "The time for today is used up."),
            (&[12], "12 minutes left for today."),
            (&[90, 5, 60], "Between 5 minutes and 1 hour 30 minutes left for today."),
            (&[0, 15], "Between nothing and 15 minutes left for today."),
        ] {
            assert_eq!(time_left(minutes), expected);
        }
    }
}
