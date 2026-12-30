//! Puts what is going on into words for the student.

use jiff::{Timestamp, ToSpan, tz::TimeZone};
use rw_policy::limits::time_in_words;
use rw_proto::{Blocked, PowerAction, ScreenState, SiteDetail, UsageSettings};
use rw_student::{
    CameraStage, Deed, News, NotesShown, RulesShown, Scene, SharedScreen, SoundLimit, TimeLeft,
    VoiceHere, VoiceStage,
};

use crate::ui::{BannerKind, NoteKind, ViewerRow};

/// The strip at the top of the screen, if one is needed. The strongest thing
/// that is happening comes first.
pub fn banner(scene: &Scene) -> Option<(BannerKind, String)> {
    let watching = &scene.watching;
    let is_shown = !watching.for_class.is_empty();
    let has_command_line = !watching.command_line.is_empty();
    let is_recorded = !watching.recording.is_empty();
    // These matter whatever else is going on.
    let command_line = has_command_line.then_some("a command line is open");
    let talk = scene.voice.as_ref().filter(|voice| voice.stage == VoiceStage::Talking);
    let microphone = talk.map(|talk| match talk.is_recorded {
        true => "what you say is being recorded",
        false => "your microphone is on",
    });
    let camera = scene.camera.as_ref().filter(|camera| camera.stage == CameraStage::On);
    let camera_is_on = camera.map(|_| "your camera is on");
    let class = is_shown.then_some("the class can see your screen");
    let recording = is_recorded.then_some("your screen is being recorded");
    let also = |more: &[Option<&str>]| -> String {
        more.iter().flatten().map(|more| format!(", and {more}")).collect()
    };
    if let Some(name) = &watching.control {
        let text = format!("{name} is using your mouse and keyboard");
        let more = also(&[command_line, microphone, camera_is_on, class, recording]);
        return Some((BannerKind::Control, text + &more));
    }
    if let Some(name) = &scene.locked_by {
        let text = format!("{name} has locked your mouse and keyboard");
        let more = also(&[command_line, microphone, camera_is_on, class, recording]);
        return Some((BannerKind::Locked, text + &more));
    }
    let (kind, names, what) = if has_command_line {
        (BannerKind::CommandLine, &watching.command_line, "using a command line on this PC")
    } else if is_shown {
        (BannerKind::Sharing, &watching.for_class, "showing your screen to the class")
    } else if is_recorded {
        (BannerKind::Recording, &watching.recording, "recording your screen")
    } else if let Some(voice) = scene.voice.as_ref().filter(|it| it.stage != VoiceStage::Ringing) {
        let VoiceHere { from, stage, is_recorded } = voice;
        let (kind, text) = match (stage, is_recorded) {
            (VoiceStage::Talking, true) => {
                let text = format!("You are talking with {from}, who is recording it");
                (BannerKind::Talking, text)
            }
            (VoiceStage::Talking, false) => {
                let text = format!("You are talking with {from}, and your microphone is on");
                (BannerKind::Talking, text)
            }
            _ => (BannerKind::Speaking, format!("{from} is speaking to you")),
        };
        return Some((kind, text + &also(&[camera_is_on])));
    } else if let Some(camera) = camera {
        return Some((BannerKind::Camera, format!("{} sees you through your camera", camera.from)));
    } else if !watching.close_up.is_empty() {
        (BannerKind::Looking, &watching.close_up, "looking at your screen")
    } else {
        return None;
    };
    let verb = if names.len() == 1 { "is" } else { "are" };
    let class = class.filter(|_| has_command_line);
    let recording = recording.filter(|_| has_command_line || is_shown);
    let more = also(&[microphone, camera_is_on, class, recording]);
    Some((kind, format!("{} {verb} {what}{more}", all_of(names))))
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

/// Everyone who is connected, and what each of them can see and hear.
pub fn viewers(scene: &Scene) -> Vec<ViewerRow> {
    let watching = &scene.watching;
    let camera = scene.camera.as_ref().filter(|camera| camera.stage == CameraStage::On);
    let row = |name: &String| {
        let voice =
            scene.voice.as_ref().filter(|voice| voice.from == *name).map(|voice| voice.stage);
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
        let (note, active) = match watching.recording.contains(name) {
            true if active => (format!("{note}, and is recording your screen"), true),
            true => ("Is recording your screen".to_owned(), true),
            false => (note.to_owned(), active),
        };
        let (note, active) = match voice {
            Some(VoiceStage::Talking) => {
                (format!("{note}. You are talking with each other."), true)
            }
            Some(VoiceStage::Speech) => (format!("{note}. Is speaking to you."), true),
            _ => (note, active),
        };
        let (note, active) = if camera.is_some_and(|camera| camera.from == *name) {
            let end = if note.ends_with('.') { "" } else { "." };
            (format!("{note}{end} Sees you through your camera."), true)
        } else {
            (note, active)
        };
        ViewerRow { name: name.into(), note: note.into(), active }
    };
    watching.connected.iter().map(row).collect()
}

/// The rules that apply here: what they are called, and who set them for how long.
pub fn rules(rules: &RulesShown, now: Timestamp, zone: &TimeZone) -> (String, String) {
    let name = if rules.name.trim().is_empty() { "Rules for this PC" } else { &rules.name };
    let set = format!("{} set these rules.", rules.from);
    let end = rules.until.and_then(|until| Timestamp::from_second(until).ok());
    let note = match end {
        Some(end) => format!("{set} They end {}.", moment(end, now, zone)),
        None => set,
    };
    (name.to_owned(), note)
}

/// Who can read what this PC notes, and for how long.
pub fn notes(notes: &NotesShown) -> String {
    let kept = match notes.settings.keep_days {
        1 => "one day".to_owned(),
        days => format!("{days} days"),
    };
    let readers = match notes.readers.as_slice() {
        [] => String::new(),
        readers => format!(" {} can read them.", all_of(readers)),
    };
    format!("{} asked for this.{readers} Each note is deleted here after {kept}.", notes.from)
}

/// What this PC notes about how it is used, and what it never does.
pub fn noted(settings: &UsageSettings) -> Vec<&'static str> {
    let programs =
        settings.programs.then_some("When you sign in, and which programs you use for how long");
    let sites = match settings.sites {
        SiteDetail::Nothing => None,
        SiteDetail::Names => Some("The names of the websites that you visit"),
        SiteDetail::Pages => Some("The title and address of every web page that you visit"),
    };
    let processes =
        settings.processes.then_some("Which programs run here, and how much they ask of this PC");
    let never = Some("Never what you type, and nothing from private windows");
    [programs, sites, processes, never].into_iter().flatten().collect()
}

/// The same in a few words.
fn noted_in_short(settings: &UsageSettings) -> String {
    let sites = match settings.sites {
        SiteDetail::Nothing => None,
        SiteDetail::Names => Some("the names of websites"),
        SiteDetail::Pages => Some("the web pages you visit"),
    };
    let parts = [settings.programs.then_some("the programs you use"), sites];
    let processes = settings.processes.then_some("what runs on this PC");
    let parts = parts.into_iter().chain([processes]).flatten().map(str::to_owned);
    all_of(&parts.collect::<Vec<_>>())
}

/// Such as "at 15:30", "tomorrow at 08:00" or "on Friday 9 January at 15:30".
fn moment(at: Timestamp, now: Timestamp, zone: &TimeZone) -> String {
    let (at, now) = (at.to_zoned_datetime(zone.clone()), now.to_zoned_datetime(zone.clone()));
    let tomorrow = now.date().checked_add(1.day()).ok();
    let day = if at.date() == now.date() {
        String::new()
    } else if Some(at.date()) == tomorrow {
        "tomorrow ".to_owned()
    } else {
        at.strftime("on %A %-d %B ").to_string()
    };
    format!("{day}at {}", at.strftime("%H:%M"))
}

/// What is left of the student's time for today.
pub fn time_left(time: &TimeLeft) -> String {
    match time.minutes {
        0 => "Your time for today is up".to_owned(),
        minutes => format!("{} left today", time_in_words(minutes)),
    }
}

/// What is about to happen because the time for today is up.
pub fn time_is_up(action: PowerAction) -> (&'static str, String) {
    let advice = if action.ends_programs() {
        "Your time for today is up. Save your work now."
    } else {
        "Your time for today is up. Your programs stay open."
    };
    (leaving(action, "").0, advice.to_owned())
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
        Deed::WantedToTalk => {
            let text = format!("{from} wanted to talk with you. You can put your hand up.");
            (NoteKind::Talk, text)
        }
        Deed::WantedToSee => {
            let text = format!("{from} wanted to see you through your camera. It stayed off.");
            (NoteKind::Camera, text)
        }
        Deed::OpenedCommandLine => {
            (NoteKind::CommandLine, format!("{from} opened a command line on this PC"))
        }
        Deed::LookedUpPc { and_people } => {
            let what = if *and_people {
                "its drives, programs and accounts, and the networks it knows"
            } else {
                "its drives, network and programs"
            };
            (NoteKind::Report, format!("{from} is looking up what this PC has: {what}"))
        }
        Deed::SetRules(name) if name.trim().is_empty() => {
            (NoteKind::Rules, format!("{from} set rules for this PC"))
        }
        Deed::SetRules(name) => (NoteKind::Rules, format!("{from} set the rules “{name}”")),
        // They may also have come to their end by themselves.
        Deed::LiftedRules => (NoteKind::Rules, "No rules apply to this PC any more".into()),
        Deed::KeepsNotes(settings) => {
            let what = noted_in_short(settings);
            let text = format!(
                "This PC keeps notes for {from}: {what}. You can look that up in Roomwright's window."
            );
            (NoteKind::Report, text)
        }
        Deed::KeepsNoNotes => {
            (NoteKind::Report, "This PC no longer keeps notes about how it is used".into())
        }
        Deed::GaveTime(minutes) => {
            (NoteKind::Time, format!("{from} gave you {} more", time_in_words(*minutes)))
        }
        Deed::TimeIsShort { text, .. } => (NoteKind::Time, format!("{from}: {}", text.trim())),
        Deed::StoppedProgram(name) => {
            (NoteKind::Blocked, format!("{name} was closed. The rules don't allow it right now."))
        }
        Deed::StoppingProgram { name, seconds } => {
            let text = format!(
                "The rules don't allow {name}. It closes in {}, so save your work.",
                countdown_in_words(*seconds)
            );
            (NoteKind::Blocked, text)
        }
        Deed::LeftPage { what, text } => {
            let what = match what {
                Blocked::Site(name) | Blocked::Program(name) => name,
                // Naming the word would only repeat it.
                Blocked::Word(_) => "A page",
            };
            let why = text.as_deref().unwrap_or("The rules don't allow it right now.");
            (NoteKind::Blocked, format!("{what} was closed. {why}"))
        }
    }
}

/// Whether the student needs longer to read this, because there is something to do or
/// to learn from it.
pub fn takes_longer(deed: &Deed) -> bool {
    matches!(
        deed,
        Deed::StoppingProgram { .. }
            | Deed::TimeIsShort { .. }
            | Deed::KeepsNotes(_)
            | Deed::WantedToTalk
            | Deed::WantedToSee
            | Deed::LeftPage { text: Some(_), .. }
    )
}

/// Such as "45 seconds" or "2 minutes".
fn countdown_in_words(seconds: u32) -> String {
    match seconds {
        seconds if seconds % 60 == 0 => time_in_words(seconds / 60),
        1 => "1 second".to_owned(),
        seconds => format!("{seconds} seconds"),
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
pub fn summary(scene: &Scene) -> String {
    let watching = &scene.watching;
    let mut text = if watching.connected.is_empty() {
        "Roomwright: nobody can see this PC right now".to_owned()
    } else {
        format!("Roomwright: {} can see this PC", all_of(&watching.connected))
    };
    if let Some(time) = &scene.time {
        text += &format!("\n{}", time_left(time));
    }
    text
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
    use rw_student::{CameraHere, Watching};

    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|&name| name.to_owned()).collect()
    }

    #[test]
    fn the_student_can_look_up_what_is_noted() {
        let settings =
            UsageSettings { programs: true, sites: SiteDetail::Pages, ..UsageSettings::default() };
        let mut shown = NotesShown {
            from: "Ms Okonkwo".into(),
            settings,
            readers: names(&["Room 12", "Mr Lind"]),
        };
        assert_eq!(
            notes(&shown),
            "Ms Okonkwo asked for this. Room 12 and Mr Lind can read them. Each note is deleted \
             here after 30 days."
        );
        let lines = noted(&settings);
        assert_eq!(lines.len(), 3);
        assert!(lines[1].contains("every web page") && lines[2].starts_with("Never"));
        shown.readers.clear();
        shown.settings.keep_days = 1;
        assert!(
            notes(&shown).ends_with("asked for this. Each note is deleted here after one day.")
        );
        assert_eq!(noted(&UsageSettings::default()).len(), 1);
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
    fn the_banner_always_tells_that_the_screen_is_recorded() {
        let mut scene = Scene::default();
        scene.watching.recording = names(&["Ms Okonkwo"]);
        let recorded = (BannerKind::Recording, "Ms Okonkwo is recording your screen".into());
        assert_eq!(banner(&scene), Some(recorded.clone()));
        scene.watching.close_up = names(&["Mr Lind"]);
        assert_eq!(banner(&scene), Some(recorded));
        for (change, start) in [
            (|it| it.watching.for_class = names(&["Mr Lind"]), "Mr Lind is showing your screen"),
            (|it| it.watching.command_line = names(&["Mr Lind"]), "Mr Lind is using a command"),
            (|it| it.locked_by = Some("Mr Lind".into()), "Mr Lind has locked"),
            (|it| it.watching.control = Some("Mr Lind".into()), "Mr Lind is using your mouse"),
        ] as [(fn(&mut Scene), &str); 4]
        {
            change(&mut scene);
            let (_, text) = banner(&scene).unwrap();
            assert!(text.starts_with(start), "{text}");
            assert!(text.ends_with(", and your screen is being recorded"), "{text}");
        }
    }

    #[test]
    fn the_banner_always_tells_that_the_microphone_is_on() {
        let voice =
            |stage, is_recorded| Some(VoiceHere { from: "Mr Lind".into(), stage, is_recorded });
        let mut scene = Scene { voice: voice(VoiceStage::Ringing, false), ..Scene::default() };
        assert_eq!(banner(&scene), None, "nobody is heard yet");
        scene.voice = voice(VoiceStage::Talking, false);
        for change in [
            |it| it.watching.recording = names(&["Mr Lind"]),
            |it| it.watching.for_class = names(&["Mr Lind"]),
            |it| it.watching.command_line = names(&["Mr Lind"]),
            |it| it.watching.control = Some("Mr Lind".into()),
        ] as [fn(&mut Scene); 4]
        {
            change(&mut scene);
            let (_, text) = banner(&scene).unwrap();
            assert!(text.contains(", and your microphone is on"), "{text}");
        }
        scene.voice = voice(VoiceStage::Talking, true);
        let (_, text) = banner(&scene).unwrap();
        assert!(text.contains(", and what you say is being recorded"), "{text}");
    }

    #[test]
    fn a_camera_that_is_on_is_never_left_out() {
        let from = || "Mr Lind".to_owned();
        let camera = |stage| Some(CameraHere { from: from(), stage, trouble: None });
        let mut scene = Scene { camera: camera(CameraStage::Asked), ..Scene::default() };
        scene.watching.connected = names(&["Mr Lind", "Ms Okonkwo"]);
        assert_eq!(banner(&scene), None, "nobody is seen yet");
        assert!(viewers(&scene).iter().all(|row| !row.note.contains("camera")));

        scene.camera = camera(CameraStage::On);
        let text = "Mr Lind sees you through your camera".to_owned();
        assert_eq!(banner(&scene), Some((BannerKind::Camera, text)));
        let sees: Vec<bool> =
            viewers(&scene).iter().map(|row| row.note.contains("through your camera.")).collect();
        assert_eq!(sees, [true, false]);
        for change in [
            |it| {
                let (stage, is_recorded) = (VoiceStage::Speech, false);
                it.voice = Some(VoiceHere { from: "Mr Lind".into(), stage, is_recorded });
            },
            |it| it.watching.recording = names(&["Mr Lind"]),
            |it| it.watching.for_class = names(&["Mr Lind"]),
            |it| it.watching.command_line = names(&["Mr Lind"]),
            |it| it.watching.control = Some("Mr Lind".into()),
        ] as [fn(&mut Scene); 5]
        {
            change(&mut scene);
            let (_, text) = banner(&scene).unwrap();
            assert!(text.contains(", and your camera is on"), "{text}");
        }
    }

    #[test]
    fn a_shared_screen_says_whose_it_is() {
        let options = ShareOptions {
            offer: 1,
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
            recording: names(&["A", "E"]),
        };
        let mut scene = Scene { watching, ..Scene::default() };
        let rows = viewers(&scene);
        let notes: Vec<_> = rows.iter().map(|row| (row.note.as_str(), row.active)).collect();
        assert_eq!(
            notes,
            [
                ("Is recording your screen", true),
                ("Is looking at your screen", true),
                ("Connected, but not showing your screen", false),
                ("Is showing your screen to the class", true),
                ("Is using a command line on this PC, and is recording your screen", true),
            ]
        );
        assert_eq!(summary(&scene), "Roomwright: A, B, C, D and E can see this PC");
        scene.watching = Watching::default();
        assert_eq!(summary(&scene), "Roomwright: nobody can see this PC right now");
        scene.time = Some(TimeLeft { minutes: 35, ..TimeLeft::default() });
        assert!(summary(&scene).ends_with("\n35 minutes left today"));
    }

    #[test]
    fn rules_say_who_set_them_and_when_they_end() {
        let zone = TimeZone::fixed(jiff::tz::offset(1));
        let now: Timestamp = "2026-12-28T13:00:00Z".parse().unwrap();
        let told = |until: Option<&str>| {
            let until = until.map(|at| at.parse::<Timestamp>().unwrap().as_second());
            let (from, name) = ("Ms Okonkwo".into(), "Exam".into());
            rules(&RulesShown { from, name, lines: Vec::new(), until }, now, &zone)
        };
        assert_eq!(told(None), ("Exam".into(), "Ms Okonkwo set these rules.".into()));
        for (until, end) in [
            ("2026-12-28T14:30:00Z", "at 15:30"),
            // It is midnight there an hour before.
            ("2026-12-28T23:15:00Z", "tomorrow at 00:15"),
            ("2027-01-08T07:05:00Z", "on Friday 8 January at 08:05"),
        ] {
            let expected = format!("Ms Okonkwo set these rules. They end {end}.");
            assert_eq!(told(Some(until)).1, expected);
        }
        let nameless = RulesShown { from: "Mr Lind".into(), ..RulesShown::default() };
        assert_eq!(rules(&nameless, now, &zone).0, "Rules for this PC");
    }

    #[test]
    fn a_student_learns_what_the_rules_do() {
        let told = |deed| news(&News { from: "Ms Okonkwo".into(), deed }).1;
        assert_eq!(told(Deed::SetRules("Exam".into())), "Ms Okonkwo set the rules “Exam”");
        assert_eq!(told(Deed::SetRules(" ".into())), "Ms Okonkwo set rules for this PC");
        let all = UsageSettings {
            programs: true,
            sites: SiteDetail::Names,
            processes: true,
            keep_days: 1,
        };
        assert_eq!(
            told(Deed::KeepsNotes(all)),
            "This PC keeps notes for Ms Okonkwo: the programs you use, the names of websites and \
             what runs on this PC. You can look that up in Roomwright's window."
        );
        assert_eq!(told(Deed::GaveTime(90)), "Ms Okonkwo gave you 1 hour 30 minutes more");
        let text = " Save your map now. ".to_owned();
        let short = told(Deed::TimeIsShort { minutes: 5, text });
        assert_eq!(short, "Ms Okonkwo: Save your map now.");
        let stopping =
            |seconds| told(Deed::StoppingProgram { name: "Star Hopper".into(), seconds });
        assert_eq!(
            stopping(60),
            "The rules don't allow Star Hopper. It closes in 1 minute, so save your work."
        );
        assert!(stopping(45).contains("in 45 seconds,"));

        let left =
            |what, text: Option<&str>| told(Deed::LeftPage { what, text: text.map(str::to_owned) });
        let site = || Blocked::Site("starhopper.example".into());
        assert_eq!(
            left(site(), Some("Not in class.")),
            "starhopper.example was closed. Not in class."
        );
        assert!(left(site(), None).ends_with("The rules don't allow it right now."));
        let word = left(Blocked::Word("casino".into()), None);
        assert!(word.starts_with("A page was closed.") && !word.contains("casino"), "{word}");
    }

    #[test]
    fn time_is_counted_in_words() {
        let left = |minutes| time_left(&TimeLeft { minutes, ..TimeLeft::default() });
        assert_eq!(left(80), "1 hour 20 minutes left today");
        assert_eq!(left(1), "1 minute left today");
        assert_eq!(left(0), "Your time for today is up");
        let (headline, advice) = time_is_up(PowerAction::SignOut);
        assert_eq!(headline, "You will be signed out");
        assert!(advice.contains("Save your work"));
        assert!(time_is_up(PowerAction::Lock).1.contains("stay open"));
    }
}
