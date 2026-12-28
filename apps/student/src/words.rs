//! Puts what is going on into words for the student.

use rw_proto::{PowerAction, ScreenState};
use rw_student::{Deed, News, Scene, SharedScreen, SoundLimit, Watching};

use crate::ui::{BannerKind, NoteKind, ViewerRow};

/// The strip at the top of the screen, if one is needed. The strongest thing
/// that is happening comes first.
pub fn banner(scene: &Scene) -> Option<(BannerKind, String)> {
    let watching = &scene.watching;
    let is_shown = !watching.for_class.is_empty();
    let has_command_line = !watching.command_line.is_empty();
    // These two matter whatever else is going on.
    let command_line = has_command_line.then_some("a command line is open");
    let class = is_shown.then_some("the class can see your screen");
    let also = |more: &[Option<&str>]| -> String {
        more.iter().flatten().map(|more| format!(", and {more}")).collect()
    };
    if let Some(name) = &watching.control {
        let text = format!("{name} is using your mouse and keyboard");
        return Some((BannerKind::Control, text + &also(&[command_line, class])));
    }
    if let Some(name) = &scene.locked_by {
        let text = format!("{name} has locked your mouse and keyboard");
        return Some((BannerKind::Locked, text + &also(&[command_line, class])));
    }
    let (kind, names, what) = if has_command_line {
        (BannerKind::CommandLine, &watching.command_line, "using a command line on this PC")
    } else if is_shown {
        (BannerKind::Sharing, &watching.for_class, "showing your screen to the class")
    } else if !watching.close_up.is_empty() {
        (BannerKind::Looking, &watching.close_up, "looking at your screen")
    } else {
        return None;
    };
    let verb = if names.len() == 1 { "is" } else { "are" };
    let class = class.filter(|_| has_command_line);
    Some((kind, format!("{} {verb} {what}{}", all_of(names), also(&[class]))))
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
        } else if watching.command_line.contains(name) {
            ("Is using a command line on this PC", true)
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

/// What is about to happen to this PC, and what to do about it.
pub fn leaving(action: PowerAction, from: &str) -> (&'static str, String) {
    match action {
        PowerAction::ShutDown => {
            ("This PC shuts down", format!("{from} is switching it off. Save your work now."))
        }
        PowerAction::Restart => {
            ("This PC restarts", format!("{from} is restarting it. Save your work now."))
        }
        PowerAction::Sleep | PowerAction::Hibernate => {
            ("This PC goes to sleep", format!("{from} asked for it. Your programs stay open."))
        }
        PowerAction::SignOut => {
            ("You will be signed out", format!("{from} asked for it. Save your work now."))
        }
        PowerAction::Lock => {
            ("This PC locks", format!("{from} asked for it. Your programs stay open."))
        }
    }
}

/// What to do once the time is up, while Windows closes one program after another.
pub const WINDING_DOWN: &str =
    "Windows is closing your programs. If one asks you something, answer it.";

/// What a teacher has just done here.
pub fn news(News { from, deed }: &News) -> (NoteKind, String) {
    match deed {
        Deed::Opened(what) => (NoteKind::Opened, format!("{from} opened {}", short(what))),
        Deed::Closed(name) => (NoteKind::Closed, format!("{from} closed {name}")),
        Deed::Closing(name) => {
            let text = format!("{from} wants to close {name}. If it asks, save your work.");
            (NoteKind::Closed, text)
        }
        Deed::SetVolume(0) => (NoteKind::Sound, format!("{from} turned the sound off")),
        Deed::SetVolume(percent) => {
            (NoteKind::Sound, format!("{from} set the sound to {percent}%"))
        }
        Deed::ShowedDesktop => (NoteKind::Desktop, format!("{from} minimised your windows")),
        Deed::Received { name, count, folder, opened } => {
            let text = match (count, opened) {
                (_, true) => format!("{from} sent you {name} and opened it"),
                (0 | 1, false) => format!("{from} sent you {name}. It is {}.", place(folder)),
                (count, false) => {
                    format!("{from} sent you {count} files. They are {}.", place(folder))
                }
            };
            (NoteKind::Received, text)
        }
        Deed::LookedFor { what, folder } => {
            let text = if what.is_empty() {
                format!("{from} is looking at which files are {}", place(folder))
            } else {
                format!("{from} is looking for files {}: {what}", place(folder))
            };
            (NoteKind::Search, text)
        }
        Deed::Collected { name, count, folder } => {
            let what = some_files(name, *count);
            (NoteKind::Collected, format!("{from} is copying {what} from {folder}"))
        }
        Deed::Deleted { name, count, folder } => {
            let what = some_files(name, *count);
            (NoteKind::Deleted, format!("{from} put {what} from {folder} into the Recycle Bin"))
        }
        Deed::OpenedCommandLine => {
            (NoteKind::CommandLine, format!("{from} opened a command line on this PC"))
        }
    }
}

fn some_files(name: &str, count: usize) -> String {
    if count <= 1 { name.to_owned() } else { format!("{count} files, such as {name},") }
}

fn place(folder: &str) -> String {
    if folder == "Desktop" { "on your desktop".into() } else { format!("in {folder}") }
}

/// How loud this PC may be for now.
pub fn sound(SoundLimit { from, loudest }: &SoundLimit) -> String {
    match loudest {
        0 => format!("{from} keeps this PC silent for now"),
        loudest => format!("{from} keeps the sound at {loudest}% or lower for now"),
    }
}

/// An address without what every address has, or a file without its folders.
fn short(what: &str) -> &str {
    if let Some((scheme, rest)) = what.split_once("://") {
        let rest = if matches!(scheme, "http" | "https") { rest } else { what };
        return rest.trim_end_matches('/');
    }
    what.rsplit(['\\', '/']).find(|part| !part.trim().is_empty()).unwrap_or(what)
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
    fn the_banner_always_tells_that_a_command_line_is_open() {
        let mut scene = Scene::default();
        scene.watching.close_up = names(&["Mr Lind"]);
        scene.watching.command_line = names(&["Ms Okonkwo"]);
        let shown = "Ms Okonkwo is using a command line on this PC";
        assert_eq!(banner(&scene), Some((BannerKind::CommandLine, shown.into())));
        scene.watching.for_class = names(&["Mr Lind"]);
        let (kind, text) = banner(&scene).unwrap();
        assert_eq!(kind, BannerKind::CommandLine);
        assert_eq!(text, format!("{shown}, and the class can see your screen"));
        scene.locked_by = Some("Mr Lind".into());
        assert_eq!(
            banner(&scene).unwrap().1,
            "Mr Lind has locked your mouse and keyboard, and a command line is open, and the class \
             can see your screen"
        );
        scene.watching.for_class.clear();
        scene.watching.control = Some("Mr Lind".into());
        assert_eq!(
            banner(&scene).unwrap().1,
            "Mr Lind is using your mouse and keyboard, and a command line is open"
        );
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
    fn a_student_learns_what_was_done_and_by_whom() {
        let told = |deed| news(&News { from: "Ms Okonkwo".into(), deed }).1;
        let opened = |what: &str| told(Deed::Opened(what.into()));
        assert_eq!(opened("https://example.org/"), "Ms Okonkwo opened example.org");
        assert_eq!(opened(r"%USERPROFILE%\Desktop\Plan.docx"), "Ms Okonkwo opened Plan.docx");
        assert_eq!(opened(r"\\server\lessons\"), "Ms Okonkwo opened lessons");
        assert_eq!(opened("ms-settings://sound"), "Ms Okonkwo opened ms-settings://sound");
        assert_eq!(opened("notepad"), "Ms Okonkwo opened notepad");
        assert_eq!(told(Deed::SetVolume(40)), "Ms Okonkwo set the sound to 40%");
        assert_eq!(told(Deed::SetVolume(0)), "Ms Okonkwo turned the sound off");
        let limit = |loudest| sound(&SoundLimit { from: "Mr Lind".into(), loudest });
        assert_eq!(limit(0), "Mr Lind keeps this PC silent for now");
        assert_eq!(limit(30), "Mr Lind keeps the sound at 30% or lower for now");
    }

    #[test]
    fn a_student_learns_what_happens_to_their_files() {
        let told = |deed| news(&News { from: "Ms Okonkwo".into(), deed }).1;
        let received = |count, folder: &str, opened| {
            let (name, folder) = ("Plan.docx".into(), folder.into());
            told(Deed::Received { name, count, folder, opened })
        };
        assert_eq!(
            received(1, "Desktop", false),
            "Ms Okonkwo sent you Plan.docx. It is on your desktop."
        );
        assert_eq!(
            received(12, r"Documents\Rain", false),
            r"Ms Okonkwo sent you 12 files. They are in Documents\Rain."
        );
        assert_eq!(received(1, "Desktop", true), "Ms Okonkwo sent you Plan.docx and opened it");

        let look =
            |what: &str| told(Deed::LookedFor { what: what.into(), folder: "Documents".into() });
        assert_eq!(look("*.docx"), "Ms Okonkwo is looking for files in Documents: *.docx");
        assert_eq!(look(""), "Ms Okonkwo is looking at which files are in Documents");

        let (name, folder) = (|| "Plan.docx".to_owned(), || "Documents".to_owned());
        let collected = |count| told(Deed::Collected { name: name(), count, folder: folder() });
        assert_eq!(collected(1), "Ms Okonkwo is copying Plan.docx from Documents");
        assert_eq!(
            collected(3),
            "Ms Okonkwo is copying 3 files, such as Plan.docx, from Documents"
        );
        let deleted = told(Deed::Deleted { name: name(), count: 1, folder: folder() });
        assert_eq!(deleted, "Ms Okonkwo put Plan.docx from Documents into the Recycle Bin");
    }

    #[test]
    fn work_is_only_at_risk_if_programs_end() {
        for action in [
            PowerAction::ShutDown,
            PowerAction::Restart,
            PowerAction::Sleep,
            PowerAction::Hibernate,
            PowerAction::SignOut,
            PowerAction::Lock,
        ] {
            let (_, advice) = leaving(action, "Ms Okonkwo");
            assert!(advice.starts_with("Ms Okonkwo "), "{advice}");
            assert_eq!(advice.contains("Save your work"), action.ends_programs(), "{advice}");
        }
    }

    #[test]
    fn everyone_connected_is_listed_with_what_they_see() {
        let watching = Watching {
            connected: names(&["A", "B", "C", "D", "E"]),
            on_wall: names(&["A", "B"]),
            close_up: names(&["B", "D", "E"]),
            for_class: names(&["D"]),
            control: None,
            command_line: names(&["E"]),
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
                ("Is using a command line on this PC", true),
            ]
        );
        assert_eq!(summary(&watching), "Roomwright: A, B, C, D and E can see this PC");
        assert_eq!(summary(&Watching::default()), "Roomwright: nobody can see this PC right now");
    }
}
