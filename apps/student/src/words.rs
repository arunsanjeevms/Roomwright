//! Puts what is going on into words for the student.

use rw_student::{Scene, Watching};

use crate::ui::{BannerKind, ViewerRow};

/// The strip at the top of the screen, if one is needed. The strongest thing
/// that is happening comes first.
pub fn banner(scene: &Scene) -> Option<(BannerKind, String)> {
    let watching = &scene.watching;
    if let Some(name) = &watching.control {
        return Some((BannerKind::Control, format!("{name} is using your mouse and keyboard")));
    }
    if let Some(name) = &scene.locked_by {
        return Some((BannerKind::Locked, format!("{name} has locked your mouse and keyboard")));
    }
    if watching.close_up.is_empty() {
        return None;
    }
    let verb = if watching.close_up.len() == 1 { "is" } else { "are" };
    let names = all_of(&watching.close_up);
    Some((BannerKind::Looking, format!("{names} {verb} looking at your screen")))
}

/// Everyone who is connected, and what each of them can see.
pub fn viewers(watching: &Watching) -> Vec<ViewerRow> {
    let row = |name: &String| {
        let (note, active) = if watching.control.as_ref() == Some(name) {
            ("Is using your mouse and keyboard", true)
        } else if watching.close_up.contains(name) {
            ("Is looking at your screen", true)
        } else if watching.on_wall.contains(name) {
            ("Sees your screen among the others", false)
        } else {
            ("Connected, but not showing your screen", false)
        };
        ViewerRow { name: name.into(), note: note.into(), active }
    };
    watching.connected.iter().map(row).collect()
}

/// What the tray icon says when the pointer rests on it.
pub fn summary(watching: &Watching) -> String {
    if watching.connected.is_empty() {
        "Roomwright: nobody can see this PC right now".to_owned()
    } else {
        format!("Roomwright: {} can see this PC", all_of(&watching.connected))
    }
}

fn all_of(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [name] => name.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|&name| name.to_owned()).collect()
    }

    #[test]
    fn the_banner_names_the_strongest_thing_going_on() {
        let mut scene = Scene::default();
        scene.watching.connected = names(&["Ms Okonkwo", "Mr Lind"]);
        scene.watching.on_wall = names(&["Ms Okonkwo"]);
        assert_eq!(banner(&scene), None, "the board alone doesn't put a strip on every screen");

        scene.watching.close_up = names(&["Mr Lind", "Ms Okonkwo"]);
        let (kind, text) = banner(&scene).unwrap();
        assert_eq!(kind, BannerKind::Looking);
        assert_eq!(text, "Mr Lind and Ms Okonkwo are looking at your screen");

        scene.locked_by = Some("Ms Okonkwo".into());
        assert_eq!(banner(&scene).unwrap().0, BannerKind::Locked);
        scene.watching.control = Some("Mr Lind".into());
        assert_eq!(banner(&scene).unwrap().1, "Mr Lind is using your mouse and keyboard");
    }

    #[test]
    fn everyone_connected_is_listed_with_what_they_see() {
        let watching = Watching {
            connected: names(&["A", "B", "C"]),
            on_wall: names(&["A", "B"]),
            close_up: names(&["B"]),
            control: None,
        };
        let rows = viewers(&watching);
        let notes: Vec<_> = rows.iter().map(|row| (row.note.as_str(), row.active)).collect();
        assert_eq!(
            notes,
            [
                ("Sees your screen among the others", false),
                ("Is looking at your screen", true),
                ("Connected, but not showing your screen", false),
            ]
        );
        assert_eq!(summary(&watching), "Roomwright: A, B and C can see this PC");
        assert_eq!(summary(&Watching::default()), "Roomwright: nobody can see this PC right now");
    }
}
