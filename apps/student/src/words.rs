//! Puts what is going on into words for the student.

use rw_proto::ScreenState;
use rw_student::{Scene, SharedScreen, Watching};

use crate::ui::{BannerKind, ViewerRow};

/// The strip at the top of the screen, if one is needed. The strongest thing
/// that is happening comes first.
pub fn banner(scene: &Scene) -> Option<(BannerKind, String)> {
    let watching = &scene.watching;
    // That the others can see it matters whatever else is going on.
    let also =
        if watching.for_class.is_empty() { "" } else { ", and the class can see your screen" };
    if let Some(name) = &watching.control {
        let text = format!("{name} is using your mouse and keyboard{also}");
        return Some((BannerKind::Control, text));
    }
    if let Some(name) = &scene.locked_by {
        let text = format!("{name} has locked your mouse and keyboard{also}");
        return Some((BannerKind::Locked, text));
    }
    let (kind, names, what) = if !watching.for_class.is_empty() {
        (BannerKind::Sharing, &watching.for_class, "showing your screen to the class")
    } else if !watching.close_up.is_empty() {
        (BannerKind::Looking, &watching.close_up, "looking at your screen")
    } else {
        return None;
    };
    let verb = if names.len() == 1 { "is" } else { "are" };
    Some((kind, format!("{} {verb} {what}", all_of(names))))
}

/// Who shows whose screen.
pub fn shared(shared: &SharedScreen) -> String {
    match &shared.options.whose {
        None => format!("{} is showing their screen", shared.from),
        Some(student) => format!("{} is showing {student}'s screen", shared.from),
    }
}

/// What a saved picture of a shared screen is called.
pub fn whose(shared: &SharedScreen) -> String {
    format!("{}'s screen", shared.options.whose.as_ref().unwrap_or(&shared.from))
}

/// Why a shared screen shows no picture.
pub fn pause(state: ScreenState) -> &'static str {
    match state {
        ScreenState::Live => "",
        ScreenState::Protected => {
            "Windows is asking for a password or permission there. That stays private, and the \
             picture comes back afterwards."
        }
        ScreenState::NoUser => "Nobody is signed in on that PC right now.",
        ScreenState::Unavailable => "The picture has stopped. It comes back by itself.",
    }
}

/// Everyone who is connected, and what each of them can see.
pub fn viewers(watching: &Watching) -> Vec<ViewerRow> {
    let row = |name: &String| {
        let (note, active) = if watching.control.as_ref() == Some(name) {
            ("Is using your mouse and keyboard", true)
        } else if watching.for_class.contains(name) {
            ("Is showing your screen to the class", true)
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
    use rw_proto::{ShareOptions, StreamId};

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
    fn the_banner_always_tells_that_the_class_can_see() {
        let mut scene = Scene::default();
        scene.watching.close_up = names(&["Mr Lind"]);
        scene.watching.for_class = names(&["Ms Okonkwo"]);
        let shown = (BannerKind::Sharing, "Ms Okonkwo is showing your screen to the class".into());
        assert_eq!(banner(&scene), Some(shown));
        scene.locked_by = Some("Ms Okonkwo".into());
        let and_locked = "Ms Okonkwo has locked your mouse and keyboard, and the class can see your \
                          screen";
        assert_eq!(banner(&scene).unwrap(), (BannerKind::Locked, and_locked.into()));
        scene.watching.control = Some("Mr Lind".into());
        assert!(banner(&scene).unwrap().1.ends_with("and the class can see your screen"));
    }

    #[test]
    fn a_shared_screen_says_whose_it_is() {
        let options = ShareOptions {
            stream: StreamId(1000),
            whose: None,
            full_screen: true,
            can_close: false,
            can_save: true,
            lock_input: false,
            can_control: false,
        };
        let mut screen = SharedScreen { from: "Ms Okonkwo".into(), options };
        assert_eq!(shared(&screen), "Ms Okonkwo is showing their screen");
        assert_eq!(whose(&screen), "Ms Okonkwo's screen");
        screen.options.whose = Some("Amira Khan".into());
        assert_eq!(shared(&screen), "Ms Okonkwo is showing Amira Khan's screen");
        assert_eq!(whose(&screen), "Amira Khan's screen");
    }

    #[test]
    fn everyone_connected_is_listed_with_what_they_see() {
        let watching = Watching {
            connected: names(&["A", "B", "C", "D"]),
            on_wall: names(&["A", "B"]),
            close_up: names(&["B", "D"]),
            for_class: names(&["D"]),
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
                ("Is showing your screen to the class", true),
            ]
        );
        assert_eq!(summary(&watching), "Roomwright: A, B, C and D can see this PC");
        assert_eq!(summary(&Watching::default()), "Roomwright: nobody can see this PC right now");
    }
}
