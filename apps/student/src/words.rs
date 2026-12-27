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
