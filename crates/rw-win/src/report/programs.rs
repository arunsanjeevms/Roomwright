//! Installed programs, out of the list from which Windows removes them again.
//!
//! Apps from the Store aren't in it.

use std::collections::HashSet;

use rw_proto::{Day, InstalledProgram};

use crate::{
    WinError,
    hardware::tidy,
    registry::{Key, Root, Value},
};

const UNINSTALL: &str = r"Microsoft\Windows\CurrentVersion\Uninstall";

pub(super) fn list() -> Result<Vec<InstalledProgram>, WinError> {
    let mut found = Vec::new();
    for software in ["SOFTWARE", r"SOFTWARE\WOW6432Node"] {
        found.extend(within(Root::Machine, &format!(r"{software}\{UNINSTALL}"), false)?);
    }
    // Everyone who is signed in, under their number. A service sees all of them, and
    // everybody else only their own.
    let users = Key::open(Root::Users, "")?.map_or_else(|| Ok(Vec::new()), |key| key.keys())?;
    for user in users.iter().filter(|user| user.starts_with("S-1-") && !user.ends_with("_Classes"))
    {
        let path = format!(r"{user}\SOFTWARE\{UNINSTALL}");
        found.extend(within(Root::Users, &path, true).unwrap_or_default());
    }
    Ok(in_order(found))
}

/// By name, and each only once, although some are in both lists.
fn in_order(mut found: Vec<InstalledProgram>) -> Vec<InstalledProgram> {
    let mut known = HashSet::new();
    found.retain(|program| known.insert((program.name.clone(), program.version.clone())));
    found.sort_by_cached_key(|program| (program.name.to_lowercase(), program.version.clone()));
    found
}

fn within(root: Root, path: &str, for_one_user: bool) -> Result<Vec<InstalledProgram>, WinError> {
    let Some(list) = Key::open(root, path)? else { return Ok(Vec::new()) };
    let programs = list.keys()?.into_iter().filter_map(|name| {
        let key = Key::open(root, &format!(r"{path}\{name}")).ok()??;
        program(&key, for_one_user)
    });
    Ok(programs.collect())
}

/// `None` for what Windows doesn't show in its own list either: updates, and parts of
/// something else.
fn program(key: &Key, for_one_user: bool) -> Option<InstalledProgram> {
    let get = |name| key.get(name).ok().flatten();
    let text = |name| get(name).and_then(Value::into_text).and_then(|text| tidy(&text));
    let is_set = |name| matches!(get(name), Some(Value::Number(number)) if number != 0);
    let is_part = is_set("SystemComponent")
        || text("ParentKeyName").is_some()
        || text("ParentDisplayName").is_some()
        || text("ReleaseType").is_some_and(|kind| kind.contains("Update") || kind == "Hotfix");
    let can_go = text("UninstallString").is_some() || is_set("WindowsInstaller");
    if is_part || !can_go {
        return None;
    }
    Some(InstalledProgram {
        name: text("DisplayName")?,
        version: text("DisplayVersion").unwrap_or_default(),
        publisher: text("Publisher").unwrap_or_default(),
        installed: text("InstallDate").and_then(|day| day_in(&day)),
        for_one_user,
    })
}

/// Eight digits, the year first. Some programs write something else, and then nobody
/// can tell the day from the month.
fn day_in(text: &str) -> Option<Day> {
    if text.len() != 8 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let (year, month, day) =
        (text[..4].parse().ok()?, text[4..6].parse().ok()?, text[6..].parse().ok()?);
    let is_day = year >= 1980 && (1..=12).contains(&month) && (1..=31).contains(&day);
    is_day.then_some((year, month, day))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::tests::TestKey;

    #[test]
    fn only_what_people_call_a_program_is_listed() {
        let place = TestKey::new("programs");
        let add = |name: &str, values: &[(&str, Value)]| {
            let key = Key::create(Root::ThisUser, &format!(r"{}\{name}", place.0)).unwrap();
            for (name, value) in values {
                key.set(name, value).unwrap();
            }
        };
        let (named, goes) = ("DisplayName", ("UninstallString", Value::from("remove.exe")));
        add(
            "a",
            &[
                (named, Value::from("  Paper \u{7} Plane ")),
                ("DisplayVersion", Value::from("2.1")),
                ("Publisher", Value::from("Fold & Sons")),
                ("InstallDate", Value::from("20260914")),
                goes.clone(),
            ],
        );
        add("b", &[(named, Value::from("Abacus")), ("WindowsInstaller", Value::Number(1))]);
        add(
            "part",
            &[(named, Value::from("Part")), ("SystemComponent", Value::Number(1)), goes.clone()],
        );
        add(
            "update",
            &[(named, Value::from("Update")), ("ParentKeyName", Value::from("a")), goes.clone()],
        );
        add(
            "fix",
            &[
                (named, Value::from("Fix")),
                ("ReleaseType", Value::from("Security Update")),
                goes.clone(),
            ],
        );
        add("nameless", &[goes]);
        add("stuck", &[(named, Value::from("Leftover"))]);
        let list = in_order(within(Root::ThisUser, &place.0, true).unwrap());
        let abacus = InstalledProgram {
            name: "Abacus".into(),
            for_one_user: true,
            ..InstalledProgram::default()
        };
        let plane = InstalledProgram {
            name: "Paper Plane".into(),
            version: "2.1".into(),
            publisher: "Fold & Sons".into(),
            installed: Some((2026, 9, 14)),
            for_one_user: true,
        };
        assert_eq!(list, [abacus, plane.clone()]);
        assert_eq!(in_order(vec![plane.clone(), plane.clone()]), [plane]);
        assert_eq!(within(Root::ThisUser, r"Software\Nothing like this", true).unwrap(), []);
    }

    #[test]
    fn days_are_read_only_if_they_are_clear() {
        assert_eq!(day_in("20261229"), Some((2026, 12, 29)));
        for text in ["", "12/29/2026", "20261329", "20261232", "00000000", "2026122", "2026é22"] {
            assert_eq!(day_in(text), None, "{text}");
        }
    }
}
