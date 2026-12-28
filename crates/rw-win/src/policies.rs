//! Settings in the registry that Windows and browsers keep to, for a while.
//!
//! A school may have settings of its own in the same places. So whatever is changed
//! here is written into a journal first, together with what was there before. That
//! way it can be taken back exactly, even after a power cut, and nothing that others
//! have set is lost.

use std::{collections::HashSet, fmt};

use serde::{Deserialize, Serialize};

use crate::{
    WinError,
    registry::{Key, Root, Value, delete_if_empty},
};

/// A key in the registry.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Place {
    pub root: Root,
    pub path: String,
}

impl Place {
    pub fn new(root: Root, path: impl Into<String>) -> Self {
        Self { root, path: path.into() }
    }

    /// The keys above this one, the nearest first.
    fn above(&self) -> impl Iterator<Item = Self> {
        let ends: Vec<_> = self.path.rmatch_indices('\\').map(|(at, _)| at).collect();
        ends.into_iter().map(|end| Self::new(self.root, &self.path[..end]))
    }

    /// The settings of an account are only there while it is signed in.
    fn is_away(&self) -> bool {
        let account = self.path.split('\\').next().unwrap_or_default();
        self.root == Root::Users && !matches!(Key::open(Root::Users, account), Ok(Some(_)))
    }
}

/// Something that has to stand in the registry for now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// Only the key itself. Some browsers notice changes only in keys that were
    /// there when they started.
    Key(Place),
    /// This value under this name, whatever stood there before.
    Value { place: Place, name: String, value: Value },
    /// These entries in a list whose names are numbers, beside the entries of others.
    List { place: Place, entries: Vec<String> },
}

impl Wanted {
    pub fn number(place: &Place, name: &str, number: u32) -> Self {
        Self::Value { place: place.clone(), name: name.to_owned(), value: number.into() }
    }

    fn place(&self) -> &Place {
        match self {
            Self::Key(place) | Self::Value { place, .. } | Self::List { place, .. } => place,
        }
    }
}

/// One value that isn't as others left it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Change {
    #[serde(flatten)]
    place: Place,
    name: String,
    ours: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before: Option<Value>,
}

/// Everything that has been changed and not been taken back yet.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Journal {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    keys: Vec<Place>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    changes: Vec<Change>,
}

/// A value and where it belongs.
#[derive(Clone, PartialEq, Eq)]
struct Target {
    place: Place,
    name: String,
    value: Value,
}

impl Change {
    fn is(&self, target: &Target) -> bool {
        self.place == target.place && self.name == target.name && self.ours == target.value
    }

    /// Whether what stands there now is what was written there.
    fn stands(&self) -> Result<bool, WinError> {
        Ok(current(&self.place, &self.name)?.as_ref() == Some(&self.ours))
    }

    /// Puts back what was there before, unless somebody else has changed it since.
    /// Returns whether that is settled.
    fn take_back(&self) -> Result<bool, WinError> {
        if self.place.is_away() {
            return Ok(false);
        }
        if self.stands()?
            && let Some(key) = Key::open_to_change(self.place.root, &self.place.path)?
        {
            match &self.before {
                Some(before) => key.set(&self.name, before)?,
                None => key.remove(&self.name)?,
            }
        }
        Ok(true)
    }
}

fn current(place: &Place, name: &str) -> Result<Option<Value>, WinError> {
    Key::open(place.root, &place.path)?.map_or(Ok(None), |key| key.get(name))
}

impl Journal {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.keys.is_empty()
    }

    /// The accounts with settings that wait until they can be put back, because
    /// nobody is signed in to them.
    pub fn away(&self) -> Vec<String> {
        let mut accounts: Vec<_> = self
            .changes
            .iter()
            .map(|change| &change.place)
            .filter(|place| place.is_away())
            .filter_map(|place| Some(place.path.split('\\').next()?.to_owned()))
            .collect();
        accounts.sort_unstable();
        accounts.dedup();
        accounts
    }

    /// Leaves out everything about an account that doesn't exist any more.
    pub fn forget(&mut self, account: &str) {
        let is_other = |place: &Place| {
            place.root != Root::Users || place.path.split('\\').next() != Some(account)
        };
        self.keys.retain(is_other);
        self.changes.retain(|change| is_other(&change.place));
    }

    /// Changes the registry so that everything wanted stands there, and takes back
    /// whatever isn't wanted any more. `save` has to put the journal on the disk;
    /// if it can't, nothing new is changed. Returns what didn't work.
    pub fn bring_in_line<E: fmt::Display>(
        &mut self,
        wanted: &[Wanted],
        mut save: impl FnMut(&Self) -> Result<(), E>,
    ) -> Vec<String> {
        let mut work = Work { journal: self.clone(), problems: Vec::new() };
        let targets = work.targets(wanted);
        work.take_back(wanted, &targets);
        let due = work.note(wanted, &targets);
        if work.journal != *self
            && let Err(error) = save(&work.journal)
        {
            work.problems.push(format!("what is changed can't be written down: {error}"));
            // What has been taken back already can stay in the book. It isn't there
            // any more, so nothing will happen to it.
            return work.problems;
        }
        self.clone_from(&work.journal);
        work.write(wanted, &due);
        if work.journal != *self {
            self.clone_from(&work.journal);
            if let Err(error) = save(self) {
                work.problems.push(format!("what is changed can't be written down: {error}"));
            }
        }
        work.problems
    }
}

struct Work {
    journal: Journal,
    problems: Vec<String>,
}

impl Work {
    fn check<T>(&mut self, result: Result<T, WinError>) -> Option<T> {
        result
            .map_err(|error| {
                let problem = error.to_string();
                if !self.problems.contains(&problem) {
                    self.problems.push(problem);
                }
            })
            .ok()
    }

    /// Every single value, with a number for each entry of a list.
    fn targets(&mut self, wanted: &[Wanted]) -> Vec<Target> {
        let mut targets = Vec::new();
        for want in wanted {
            match want {
                Wanted::Key(_) => {}
                Wanted::Value { place, name, value } => {
                    let (place, name, value) = (place.clone(), name.clone(), value.clone());
                    targets.push(Target { place, name, value });
                }
                Wanted::List { place, entries } => {
                    let numbered = number(&self.journal, place, entries);
                    targets.extend(self.check(numbered).unwrap_or_default());
                }
            }
        }
        targets
    }

    fn take_back(&mut self, wanted: &[Wanted], targets: &[Target]) {
        for change in std::mem::take(&mut self.journal.changes) {
            let is_wanted = targets.iter().any(|target| change.is(target));
            if is_wanted || self.check(change.take_back()) != Some(true) {
                self.journal.changes.push(change);
            }
        }
        // The innermost keys first, or the outer ones wouldn't be empty.
        let mut keys = std::mem::take(&mut self.journal.keys);
        keys.sort_by_key(|key| std::cmp::Reverse(key.path.len()));
        for key in keys {
            let is_used = wanted.iter().any(|want| {
                let place = want.place();
                *place == key || place.above().any(|above| above == key)
            });
            let is_gone = !is_used
                && !key.is_away()
                && self.check(delete_if_empty(key.root, &key.path)) == Some(true);
            if !is_gone {
                self.journal.keys.push(key);
            }
        }
    }

    /// Writes down what is about to change. Returns the values that have to be set.
    fn note(&mut self, wanted: &[Wanted], targets: &[Target]) -> Vec<Target> {
        for want in wanted {
            let place = want.place();
            for key in std::iter::once(place.clone()).chain(place.above()) {
                match self.check(Key::open(key.root, &key.path)) {
                    Some(None) if !self.journal.keys.contains(&key) => self.journal.keys.push(key),
                    Some(None) => {}
                    // Everything above it is there as well.
                    Some(Some(_)) | None => break,
                }
            }
        }
        let mut due = Vec::new();
        for target in targets {
            let Some(now) = self.check(current(&target.place, &target.name)) else { continue };
            // Either it's done already, or others want the same.
            if now.as_ref() == Some(&target.value) {
                continue;
            }
            self.journal.changes.retain(|change| !change.is(target));
            self.journal.changes.push(Change {
                place: target.place.clone(),
                name: target.name.clone(),
                ours: target.value.clone(),
                before: now,
            });
            due.push(target.clone());
        }
        due
    }

    fn write(&mut self, wanted: &[Wanted], due: &[Target]) {
        for want in wanted {
            if let Wanted::Key(key) = want {
                self.check(Key::create(key.root, &key.path));
            }
        }
        for target in due {
            let Target { place, name, value } = target;
            let set = Key::create(place.root, &place.path).and_then(|key| key.set(name, value));
            if self.check(set).is_none() {
                self.journal.changes.retain(|change| !change.is(target));
            }
        }
    }
}

/// Gives each entry of a list a number that nobody else uses. Entries that are there
/// already keep theirs, and those that somebody else has written don't need one.
fn number(journal: &Journal, place: &Place, entries: &[String]) -> Result<Vec<Target>, WinError> {
    let mut ours = Vec::new();
    for change in journal.changes.iter().filter(|change| change.place == *place) {
        if change.stands()? {
            ours.push(change);
        }
    }
    let mut taken = HashSet::new();
    let mut by_others = HashSet::new();
    if let Some(key) = Key::open(place.root, &place.path)? {
        for name in key.names()? {
            if !ours.iter().any(|change| change.name == name)
                && let Some(Value::Text(text)) = key.get(&name)?
            {
                by_others.insert(text);
            }
            taken.insert(name);
        }
    }
    let mut free = (1u32..).map(|number| number.to_string()).filter(|name| !taken.contains(name));
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    for entry in entries {
        if by_others.contains(entry) || !seen.insert(entry) {
            continue;
        }
        let value = Value::from(entry.as_str());
        let name = match ours.iter().find(|change| change.ours == value) {
            Some(change) => change.name.clone(),
            None => free.next().unwrap_or_default(),
        };
        targets.push(Target { place: place.clone(), name, value });
    }
    Ok(targets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::tests::TestKey;

    /// A made-up set of policies, and a journal on a made-up disk.
    struct Pc {
        root: TestKey,
        journal: Journal,
        disk: Journal,
    }

    impl Pc {
        fn new(name: &str) -> Self {
            Self { root: TestKey::new(name), journal: Journal::default(), disk: Journal::default() }
        }

        fn place(&self, below: &str) -> Place {
            Place::new(Root::ThisUser, format!(r"{}\{below}", self.root.0))
        }

        /// What the school has set by itself.
        fn school(&self, below: &str, name: &str, value: impl Into<Value>) {
            let place = self.place(below);
            Key::create(place.root, &place.path).unwrap().set(name, &value.into()).unwrap();
        }

        fn enforce(&mut self, wanted: &[Wanted]) {
            let disk = &mut self.disk;
            let problems = self.journal.bring_in_line(wanted, |journal| {
                disk.clone_from(journal);
                Ok::<_, String>(())
            });
            assert!(problems.is_empty(), "{problems:?}");
            assert_eq!(self.disk, self.journal);
        }

        fn get(&self, below: &str, name: &str) -> Option<Value> {
            current(&self.place(below), name).unwrap()
        }

        fn list(&self, below: &str) -> Vec<(String, String)> {
            let place = self.place(below);
            let Some(key) = Key::open(place.root, &place.path).unwrap() else { return Vec::new() };
            let mut names = key.names().unwrap();
            names.sort_by_key(|name| name.parse::<u32>().unwrap());
            let text = |name: &String| match key.get(name).unwrap() {
                Some(Value::Text(text)) => text,
                other => panic!("{other:?}"),
            };
            names.iter().map(|name| (name.clone(), text(name))).collect()
        }

        fn is_there(&self, below: &str) -> bool {
            let place = self.place(below);
            Key::open(place.root, &place.path).unwrap().is_some()
        }
    }

    fn entries(place: Place, entries: &[&str]) -> Wanted {
        Wanted::List { place, entries: entries.iter().map(|entry| (*entry).to_owned()).collect() }
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(name, text)| ((*name).to_owned(), (*text).to_owned())).collect()
    }

    #[test]
    fn everything_is_as_before_afterwards() {
        let mut pc = Pc::new("before");
        pc.school("Policies", "Screen", 7);
        pc.school("Policies", "Name", "ours");
        let place = pc.place("Policies");
        let new = pc.place(r"Policies\Devices\{1}");
        let wanted = [
            Wanted::number(&place, "Screen", 1),
            Wanted::number(&place, "TaskManager", 1),
            Wanted::number(&new, "Deny_Read", 1),
        ];
        for _ in 0..2 {
            pc.enforce(&wanted);
            assert_eq!(pc.get("Policies", "Screen"), Some(Value::Number(1)));
            assert_eq!(pc.get("Policies", "TaskManager"), Some(Value::Number(1)));
            assert_eq!(pc.get(r"Policies\Devices\{1}", "Deny_Read"), Some(Value::Number(1)));
            assert_eq!(pc.journal.changes.len(), 3);
        }
        // One of them goes, the others stay.
        pc.enforce(&wanted[1..]);
        assert_eq!(pc.get("Policies", "Screen"), Some(Value::Number(7)));
        assert_eq!(pc.get("Policies", "TaskManager"), Some(Value::Number(1)));

        pc.enforce(&[]);
        assert_eq!(pc.get("Policies", "Screen"), Some(Value::Number(7)));
        assert_eq!(pc.get("Policies", "Name"), Some(Value::from("ours")));
        assert_eq!(pc.get("Policies", "TaskManager"), None);
        assert!(!pc.is_there(r"Policies\Devices") && pc.is_there("Policies"));
        assert!(pc.journal.is_empty());
    }

    #[test]
    fn what_others_want_stays_theirs() {
        let mut pc = Pc::new("others");
        let place = pc.place("Policies");
        // The school wants the same, so it isn't ours to take back.
        pc.school("Policies", "Print", 1);
        pc.enforce(&[Wanted::number(&place, "Print", 1), Wanted::number(&place, "Usb", 1)]);
        pc.enforce(&[]);
        assert_eq!(pc.get("Policies", "Print"), Some(Value::Number(1)));

        // Somebody changes it in the meantime.
        pc.enforce(&[Wanted::number(&place, "Usb", 1)]);
        pc.school("Policies", "Usb", 5);
        pc.enforce(&[]);
        assert_eq!(pc.get("Policies", "Usb"), Some(Value::Number(5)));
        pc.enforce(&[Wanted::number(&place, "Usb", 1)]);
        pc.school("Policies", "Usb", 6);
        // The next look brings it in line again, and still knows what others want.
        pc.enforce(&[Wanted::number(&place, "Usb", 1)]);
        assert_eq!(pc.get("Policies", "Usb"), Some(Value::Number(1)));
        pc.enforce(&[]);
        assert_eq!(pc.get("Policies", "Usb"), Some(Value::Number(6)));
    }

    #[test]
    fn lists_grow_beside_those_of_others() {
        let mut pc = Pc::new("lists");
        let list = r"Browser\Blocked";
        pc.school(list, "1", "school.example");
        pc.school(list, "3", "games.example");
        let place = pc.place(list);
        pc.enforce(&[entries(place.clone(), &["a.example", "games.example", "b.example"])]);
        let theirs = [("1", "school.example"), ("3", "games.example")];
        let both = [theirs[0], ("2", "a.example"), theirs[1], ("4", "b.example")];
        assert_eq!(pc.list(list), pairs(&both));

        // One stays under its number, one goes, one is new.
        pc.enforce(&[entries(place.clone(), &["c.example", "b.example", "c.example"])]);
        let changed = [theirs[0], ("2", "a.example"), theirs[1], ("4", "b.example")];
        assert_ne!(pc.list(list), pairs(&changed));
        let texts: Vec<_> = pc.list(list).into_iter().map(|(_, text)| text).collect();
        assert_eq!(texts.len(), 4);
        assert!(texts.contains(&"c.example".to_owned()));
        assert_eq!(pc.get(list, "4"), Some(Value::from("b.example")));

        // The school's own settings are written anew, over ours.
        pc.school(list, "4", "chat.example");
        pc.enforce(&[entries(place, &["c.example", "b.example"])]);
        assert_eq!(pc.get(list, "4"), Some(Value::from("chat.example")));
        assert!(pc.list(list).iter().any(|(_, text)| text == "b.example"));

        pc.enforce(&[]);
        assert_eq!(pc.list(list), pairs(&[theirs[0], theirs[1], ("4", "chat.example")]));
    }

    #[test]
    fn a_new_list_starts_with_one() {
        let mut pc = Pc::new("new list");
        let place = pc.place(r"Browser\Allowed");
        pc.enforce(&[Wanted::Key(pc.place("Browser")), entries(place, &["a", "b"])]);
        assert_eq!(pc.list(r"Browser\Allowed"), pairs(&[("1", "a"), ("2", "b")]));
        // The outer key stays for browsers that watch it.
        pc.enforce(&[Wanted::Key(pc.place("Browser"))]);
        assert!(!pc.is_there(r"Browser\Allowed") && pc.is_there("Browser"));
        pc.enforce(&[]);
        assert!(!pc.is_there("Browser") && pc.journal.is_empty());
    }

    #[test]
    fn nothing_is_changed_without_being_written_down() {
        let mut pc = Pc::new("full disk");
        let place = pc.place("Policies");
        let wanted = [Wanted::number(&place, "Usb", 1)];
        let problems = pc.journal.bring_in_line(&wanted, |_| Err("the disk is full"));
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("the disk is full"), "{problems:?}");
        assert!(!pc.is_there("Policies") && pc.journal.is_empty());
    }

    #[test]
    fn a_power_cut_at_any_moment_does_no_harm() {
        let mut pc = Pc::new("power cut");
        pc.school("Policies", "Usb", 3);
        let place = pc.place("Policies");
        let wanted = [Wanted::number(&place, "Usb", 1), Wanted::number(&place, "Print", 1)];
        pc.enforce(&wanted);
        let written_down = pc.journal.clone();
        pc.enforce(&[]);
        // It was written down, but the power went before anything was changed.
        pc.journal = written_down.clone();
        pc.enforce(&[]);
        assert_eq!(pc.get("Policies", "Usb"), Some(Value::Number(3)));
        // The power went right after the changes. The next start finds them.
        pc.enforce(&wanted);
        pc.journal = written_down;
        pc.enforce(&[]);
        assert_eq!(pc.get("Policies", "Usb"), Some(Value::Number(3)));
        assert_eq!(pc.get("Policies", "Print"), None);
    }

    #[test]
    fn accounts_that_nobody_uses_wait() {
        let account = "S-1-5-21-1-2-3-4567";
        let place = Place::new(Root::Users, format!(r"{account}\Software\Policies"));
        assert!(place.is_away());
        let change = Change {
            place: place.clone(),
            name: "TaskManager".into(),
            ours: 1.into(),
            before: None,
        };
        let mut journal = Journal { keys: vec![place], changes: vec![change] };
        let before = journal.clone();
        let problems = journal.bring_in_line(&[], |_| Err("there is nothing to write"));
        assert_eq!((problems, &journal), (vec![], &before));
        assert_eq!(journal.away(), [account]);
        // The PC itself and this user are always there.
        assert!(!Place::new(Root::Machine, "SOFTWARE").is_away());
        assert!(!Place::new(Root::Users, "S-1-5-18").is_away());

        journal.forget("S-1-5-21-1-2-3-456");
        assert_eq!(journal, before);
        journal.forget(account);
        assert!(journal.is_empty());
    }
}
