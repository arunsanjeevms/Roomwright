//! Photographs the console with the practice class in it, for the guide, the
//! website and for looking at every window after a change. The console, the
//! connections and what the students see are real. Only the students are made up,
//! and nothing appears on this PC's own screen.
//!
//! Usage: `cargo run --example shots -- <folder> [parts of names, with commas] [scale]
//! [which part of how many, such as 1/3]`

mod show;
mod slide;

use std::{error::Error, path::PathBuf, process::Command, time::Duration};

use roomwright_console::ui::{
    CameraLook, DeskState, DeskView, EventsForm, FoundPc, HistoryForm, SheetKind, StorageForm,
    StoreState, TapeState, VoiceState,
};
use show::{Show, click_in};
use slint::{Model, ModelRc, language::ColorScheme, platform::Key};

type Done = Result<(), Box<dyn Error>>;

/// A name and what to photograph. Scenes leave the lesson as they found it.
type Scene = (&'static str, fn(&Show) -> Done);

/// The alarm goes off when the class starts, so this comes first.
const ALARM: &str = "equipment";

const CLASS: [Scene; 39] = [
    (ALARM, equipment),
    ("room", room),
    ("chosen", chosen),
    ("eyes-up", eyes_up),
    ("lock", lock),
    ("message", message),
    ("question", question),
    ("hand", hand),
    ("close-up", close_up),
    ("help", help),
    ("share", share),
    ("their-screen", their_screen),
    ("voice", voice),
    ("cameras", cameras),
    ("keys", keys),
    ("open", open),
    ("programs", programs),
    ("desktops", desktops),
    ("command-line", command_line),
    ("hand-out", hand_out),
    ("collect", collect),
    ("sound", sound),
    ("rules", rules),
    ("time-limit", time_limit),
    ("write-rules", write_rules),
    ("record", record),
    ("recordings", recordings),
    ("how-to-record", how_to_record),
    ("storage", storage),
    ("events", events),
    ("history", history),
    ("reports", reports),
    ("pc-report", pc_report),
    ("power", power),
    ("places", places),
    ("settings", settings),
    ("add-pcs", add_pcs),
    ("library", library),
    ("teachers", teachers),
];

/// While these are drawn, nobody has a hand up and every PC is there.
const BEFORE_ANYTHING_HAPPENS: [&str; 6] = [ALARM, "room", "chosen", "eyes-up", "lock", "message"];

/// For so long, a short message covers a part of the window.
const TOAST: Duration = Duration::from_millis(5_200);

/// A moment for something to be seen by the students.
const A_MOMENT: Duration = Duration::from_millis(1_400);

fn main() -> Done {
    // The pictures shouldn't tell where they were made. A program can't safely change
    // its own time zone, but it can start itself again.
    if std::env::var_os("TZ").is_none() {
        let mut again = Command::new(std::env::current_exe()?);
        let ended = again.args(std::env::args_os().skip(1)).env("TZ", "Europe/London").status()?;
        return if ended.success() { Ok(()) } else { Err("some pictures are missing".into()) };
    }
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().unwrap_or_else(|| "target/shots".into()));
    let filter = args.next().unwrap_or_default();
    // Larger than on an ordinary screen, so that they stay sharp on others.
    let scale: f32 = args.next().map_or(Ok(1.5), |scale| scale.parse())?;
    // Several can share the work, each with a class of its own.
    let share = args.next().unwrap_or_else(|| "1/1".into());
    let (part, parts) = share.split_once('/').ok_or("which part of how many?")?;
    let (part, parts): (usize, usize) = (part.parse()?, parts.parse()?);
    let is_wanted = |name: &str| filter.split(',').any(|part| name.contains(part));
    // Every off-screen stage needs a thread of its own.
    if part == 1 && is_wanted("empty") {
        let folder = folder.clone();
        let empty = std::thread::spawn(move || {
            let show = Show::open(&folder, scale, false).map_err(|error| error.to_string())?;
            let done = show.save("empty").map_err(|error| error.to_string());
            show.close();
            done
        });
        empty.join().expect("the empty room can be drawn")?;
    }
    let show = Show::open(&folder, scale, true)?;
    let scenes = CLASS.iter().filter(|(name, _)| is_wanted(name));
    let scenes: Vec<_> = scenes.skip(part.saturating_sub(1)).step_by(parts.max(1)).collect();
    if scenes.iter().all(|(name, _)| *name != ALARM) {
        show.window().invoke_hide_alarm();
    }
    let mut is_quiet = true;
    let done = scenes.into_iter().try_for_each(|(name, scene)| {
        println!("{name}");
        if is_quiet && !BEFORE_ANYTHING_HAPPENS.contains(name) {
            show.let_things_happen();
            is_quiet = false;
        }
        scene(&show)
    });
    show.close();
    done
}

/// Memory that was taken out of a PC overnight.
fn equipment(show: &Show) -> Done {
    // It flashes for three seconds, from when it is drawn for the first time.
    show.draw()?;
    show.wait(Duration::from_millis(3_500));
    show.save("equipment-alarm")?;
    show.click("Uma Berg");
    show.save("equipment-desk")?;
    show.escape();
    show.click("Show equipment");
    show.save("equipment")?;
    show.click("Everything");
    show.save("equipment-all")?;
    show.type_text("DIMM");
    show.save("equipment-search")?;
    show.click("What happened");
    show.save("equipment-past")?;
    show.click("Missing");
    show.escape();
    show.click("Uma Berg");
    show.with_control("i");
    show.click("All right as it is…");
    show.save("equipment-question")?;
    show.colours(ColorScheme::Dark);
    show.save("equipment-dark")?;
    show.colours(ColorScheme::Light);
    show.click("No");
    show.escape();
    show.escape();
    Ok(())
}

fn room(show: &Show) -> Done {
    show.save("room")?;
    show.colours(ColorScheme::Dark);
    show.save("room-dark")?;
    show.colours(ColorScheme::Light);
    show.with_control("2");
    show.save("room-grid")?;
    show.with_control("1");
    Ok(())
}

fn chosen(show: &Show) -> Done {
    show.click("Dev Patel");
    show.save("chosen-one")?;
    show.main().holding(Key::Control, |_| {
        ["Amira Khan", "Ben Otieno", "Grace Lin"].iter().for_each(|name| show.click(name));
    });
    show.save("chosen-several")?;
    show.escape();
    Ok(())
}

fn eyes_up(show: &Show) -> Done {
    show.menu("Eyes up in other words…");
    show.save("eyes-up-words")?;
    show.escape();
    show.with_control("e");
    show.wait(A_MOMENT);
    show.save("eyes-up")?;
    show.look_at("Amira Khan", |look| look.save("eyes-up-student"))?;
    show.click("Give everything back");
    show.escape();
    show.wait(A_MOMENT);
    Ok(())
}

fn lock(show: &Show) -> Done {
    ["Hugo Silva"].iter().for_each(|name| show.click(name));
    show.click("Lock mouse and keyboard");
    show.wait(A_MOMENT);
    show.save("lock")?;
    show.look_at("Hugo Silva", |look| look.save("lock-student"))?;
    show.click("Give everything back");
    show.escape();
    show.wait(A_MOMENT);
    Ok(())
}

fn message(show: &Show) -> Done {
    show.click("Send a message…");
    show.type_text("Five more minutes. Save your work and put your name in the title.");
    show.save("message")?;
    show.click("Send");
    show.wait(A_MOMENT);
    show.save("message-sent")?;
    // Leo is away, so the message stays on that screen.
    show.look_at("Leo Rossi", |look| look.save("message-student"))?;
    show.escape();
    show.click("Five more minutes. Save your work and put your name in the title.");
    show.save("message-read")?;
    show.click("Take it away");
    show.escape();
    Ok(())
}

fn question(show: &Show) -> Done {
    show.click("Ask a question…");
    show.type_text("Which step of the water cycle makes clouds?");
    show.click("My own list");
    for (number, answer) in ["Evaporation", "Condensation", "Precipitation"].iter().enumerate() {
        show.click(&format!("Answer {}", number + 1));
        show.type_text(answer);
    }
    show.save("question")?;
    show.click("Ask");
    show.wait(Duration::from_secs(7));
    show.look_at("Leo Rossi", |look| look.save("question-student"))?;
    show.escape();
    show.click("Which step of the water cycle makes clouds?");
    show.save("question-answers")?;
    show.click("Take it away");
    show.escape();
    Ok(())
}

fn hand(show: &Show) -> Done {
    show.until("Priya puts a hand up", || show.sees("Take the hand down"));
    show.save("hand")?;
    show.click("Take the hand down");
    Ok(())
}

fn close_up(show: &Show) -> Done {
    show.look_at("Kira Tanaka", |look| look.save("close-up"))?;
    show.escape();
    Ok(())
}

fn help(show: &Show) -> Done {
    show.look_at("Amira Khan", |look| {
        click_in(show, look.window(), "Help with mouse and keyboard");
        show.until("the teacher has the mouse", || look.window().get_helping());
        // Into the essay, behind the last word.
        look.click_picture(0.5, 0.62);
        look.type_text(" (Well explained! Where does snow come from?)");
        show.wait(A_MOMENT);
        look.save("help")?;
        click_in(show, look.window(), "Give mouse and keyboard back");
        Ok(())
    })?;
    show.escape();
    Ok(())
}

fn share(show: &Show) -> Done {
    show.with_control("d");
    show.save("share")?;
    show.click("Students can close it");
    show.click("Show");
    show.until("someone has closed it", || show.shared().contains("closed"));
    show.wait(A_MOMENT);
    show.save("share-bar")?;
    show.save_strip("share-strip")?;
    show.look_at("Amira Khan", |look| look.save("share-student"))?;
    show.escape();
    show.click("Stop showing");
    show.wait(A_MOMENT);

    show.with_control("d");
    show.click("In a window");
    show.click("Show");
    show.wait(A_MOMENT);
    show.click("Jonas Weber");
    show.click("Let them use my screen");
    show.wait(A_MOMENT);
    show.save("share-control")?;
    show.save_strip("share-strip-control")?;
    show.look_at("Jonas Weber", |look| look.save("share-window"))?;
    show.click("Stop showing");
    show.escape();
    show.wait(A_MOMENT);
    Ok(())
}

fn voice(show: &Show) -> Done {
    let is = |desk: &DeskView, state| desk.voice == state;
    show.click("Speak to them");
    // Those without sound come first, and then the others.
    show.until("somebody can't hear it", || {
        show.desks().iter().any(|desk| is(desk, VoiceState::Deaf))
    });
    show.wait(Duration::from_secs(2));
    show.save("voice-class")?;
    show.click("Mute");
    show.wait(A_MOMENT);
    show.save("voice-muted")?;
    show.click("Stop speaking");

    show.click("Priya Nair");
    show.click("Talk with this student");
    show.wait(Duration::from_millis(600));
    show.save("voice-calling")?;
    show.until("the student takes it", || {
        show.desks().iter().any(|desk| is(desk, VoiceState::Talking))
    });
    show.click("Record the conversation");
    // Long enough for both of them to say something a few times.
    show.wait(Duration::from_secs(24));
    show.save("voice-talking")?;
    show.colours(ColorScheme::Dark);
    show.save("voice-talking-dark")?;
    show.colours(ColorScheme::Light);
    show.look_at("Priya Nair", |look| look.save("voice-close-up"))?;
    show.click("Hang up");
    show.wait(A_MOMENT);
    show.escape();

    show.dialog(SheetKind::Recordings);
    show.save("voice-recordings")?;
    show.play("Priya Nair", |player| {
        player.jump_to_the_middle();
        player.at(r"C:\Users\Ms Okonkwo\Videos\Roomwright");
        player.save("voice-again")?;
        player.colours(ColorScheme::Dark);
        player.save("voice-again-dark")
    })?;
    show.escape();
    Ok(())
}

fn cameras(show: &Show) -> Done {
    let count = |look| show.desks().iter().filter(|desk| desk.camera == look).count();
    show.click("Ask for their cameras");
    show.wait(Duration::from_millis(1_300));
    show.save_quickly("cameras-asked")?;
    // One of them is away from the desk, and one camera is in use.
    show.until("they have answered", || count(CameraLook::Asked) == 1);
    show.until("they can all be seen", || {
        let seen = count(CameraLook::Seen);
        seen > 10 && show.desks().iter().filter(|desk| desk.face.size().width > 0).count() == seen
    });
    show.wait(A_MOMENT);
    show.save("cameras")?;
    show.click("Show faces large");
    show.wait(A_MOMENT);
    show.save("cameras-faces")?;
    show.colours(ColorScheme::Dark);
    show.save("cameras-faces-dark")?;
    show.colours(ColorScheme::Light);
    show.look_at("Kira Tanaka", |look| look.save("cameras-close-up"))?;
    show.escape();
    show.click("Stop the cameras");
    show.wait(A_MOMENT);
    Ok(())
}

fn their_screen(show: &Show) -> Done {
    show.click("Kira Tanaka");
    show.click("Show this screen to the class…");
    show.save("their-screen")?;
    show.click("Show");
    show.wait(A_MOMENT);
    show.save("their-screen-bar")?;
    show.look_at("Kira Tanaka", |look| look.save("their-screen-close-up"))?;
    show.escape();
    show.look_at("Ben Otieno", |look| look.save("their-screen-student"))?;
    show.click("Stop showing");
    show.escape();
    show.wait(A_MOMENT);
    Ok(())
}

fn keys(show: &Show) -> Done {
    show.with_control("k");
    show.type_text("Win+R\nwait 500\n\"notepad\"\nEnter");
    show.click("Name");
    show.type_text("Open Notepad");
    show.save("keys")?;
    show.escape();
    Ok(())
}

fn open(show: &Show) -> Done {
    show.click("Open…");
    show.type_text("sky.example/clouds");
    show.save("open")?;
    show.click("Open");
    show.wait(A_MOMENT);
    show.save("opened")?;
    show.look_at("Amira Khan", |look| look.save("open-student"))?;
    show.escape();
    Ok(())
}

fn programs(show: &Show) -> Done {
    show.click("Programs…");
    show.wait(A_MOMENT);
    show.save("programs")?;
    show.escape();
    // One who plays, with an essay behind the game.
    show.click("Hugo Silva");
    show.click("Programs…");
    show.wait(A_MOMENT);
    show.click("Also what works in the background");
    show.save("programs-one")?;
    show.click("Also what works in the background");
    show.click("Close");
    show.wait(Duration::from_millis(400));
    show.save("programs-asking")?;
    show.click("Done");
    show.escape();
    // One who is writing sees the question at once.
    show.click("Amira Khan");
    show.click("Programs…");
    show.wait(Duration::from_millis(400));
    show.click("Close");
    show.click("Done");
    show.look_at("Amira Khan", |look| look.save("programs-student"))?;
    show.escape();
    Ok(())
}

/// All windows are put aside. Then everyone gets a break.
fn desktops(show: &Show) -> Done {
    show.window().invoke_show_desktop();
    show.wait(A_MOMENT);
    show.save("desktops")?;
    show.wait(TOAST);
    show.window().invoke_screensaver(true);
    show.wait(A_MOMENT);
    show.save("screensaver")?;
    show.window().invoke_screensaver(false);
    show.wait(TOAST);
    Ok(())
}

fn hand_out(show: &Show) -> Done {
    show.hover(true);
    show.save("dropping")?;
    show.hover(false);
    show.click("Hand out…");
    show.save("hand-out-empty")?;
    show.click("Add files…");
    show.click("Add a folder…");
    show.click("Folder inside it");
    show.type_text("Water cycle");
    show.pick("When everything is there", 2);
    show.wait(Duration::from_millis(200));
    show.save("hand-out")?;
    show.limit_speed(Some(40 << 20));
    show.click("Hand out");
    show.wait(Duration::from_millis(3_200));
    show.save("hand-out-moving")?;
    show.colours(ColorScheme::Dark);
    show.save("hand-out-moving-dark")?;
    show.colours(ColorScheme::Light);
    assert!(!show.close_window());
    show.save("still-going")?;
    show.click("Keep it open");
    show.save("hand-out-board")?;
    show.limit_speed(None);
    // Someone tripped over a cable. That PC gets its files when it's back.
    show.until("the others have them", || show.desks().iter().all(|desk| desk.moving < 0.0));
    show.look_at("Ben Otieno", |look| look.save("hand-out-folder"))?;
    show.escape();

    // One picture, which opens on every screen.
    let picture_to_all = || {
        show.drop_picture();
        show.pick("When everything is there", 1);
        show.click("Hand out");
        show.wait(A_MOMENT);
    };
    picture_to_all();
    show.save("handed-out")?;
    show.escape();
    show.wait(A_MOMENT);
    show.save("handed-out-board")?;
    show.look_at("Kira Tanaka", |look| {
        picture_to_all();
        look.save("hand-out-student")
    })?;
    show.escape();
    show.escape();
    Ok(())
}

fn collect(show: &Show) -> Done {
    show.click("Collect…");
    show.save("collect-empty")?;
    show.type_text("*.txt; *.csv");
    show.click("Look");
    show.wait(A_MOMENT);
    show.click("Show the files of Ben Otieno");
    show.save("collect")?;
    show.click("Delete…");
    show.save("collect-delete")?;
    show.click("Keep them");
    let files = show.window().get_found_chosen();
    show.click(&format!("Collect {files} files"));
    show.wait(A_MOMENT);
    show.save("collected")?;
    show.escape();
    show.look_at("Ben Otieno", |look| {
        show.click("Collect…");
        show.click("Look");
        show.wait(A_MOMENT);
        show.click("Collect 2 files");
        show.wait(A_MOMENT);
        look.save("collect-student")
    })?;
    show.escape();
    show.escape();
    Ok(())
}

fn sound(show: &Show) -> Done {
    show.click("Sound…");
    show.save("sound")?;
    show.click("Limit it");
    show.save("sound-limit")?;
    show.click("Limit");
    show.wait(A_MOMENT);
    show.save("sound-limited")?;
    show.click("Up to 30%");
    show.click("Silence");
    show.save("sound-silence")?;
    show.click("End the limit");
    Ok(())
}

fn rules(show: &Show) -> Done {
    show.click("Rules…");
    show.save("rules")?;
    show.click("No games");
    show.click("Use “No games”");
    show.until("Hugo has tried it once more", || {
        show.window().get_needs().iter().any(|need| need.title == "Hugo Silva")
    });
    show.save("rules-board")?;
    show.colours(ColorScheme::Dark);
    show.save("rules-board-dark")?;
    show.colours(ColorScheme::Light);
    show.look_at("Hugo Silva", |look| look.save("rules-student"))?;
    show.save("rules-chosen")?;
    show.escape();
    show.click("Rules…");
    show.save("rules-now")?;
    show.colours(ColorScheme::Dark);
    show.save("rules-now-dark")?;
    show.colours(ColorScheme::Light);
    show.escape();
    show.click("Pause rules");
    show.wait(A_MOMENT);
    show.save("rules-paused")?;
    show.click("Resume rules");
    show.wait(A_MOMENT);

    // Two of them get something else for half an hour.
    show.main().holding(Key::Control, |_| {
        ["Chloé Martin", "Noah Fischer"].iter().for_each(|name| show.click(name));
    });
    show.click("Rules…");
    show.click("Rivers project");
    show.pick("How long", 1);
    show.save("rules-for-a-while")?;
    show.click("Use “Rivers project”");
    show.wait(A_MOMENT);
    show.save("rules-two")?;
    show.escape();
    show.save("rules-several")?;
    for _ in 0..2 {
        show.click("Rules…");
        if show.sees("End the rules") {
            show.click("End the rules");
        }
        show.escape();
        show.wait(A_MOMENT);
    }
    Ok(())
}

fn time_limit(show: &Show) -> Done {
    show.click("Kira Tanaka");
    show.click("Rules…");
    show.click("One hour a day");
    show.click("Use “One hour a day”");
    show.wait(A_MOMENT);
    show.save("time-limit")?;
    show.click("Give more time…");
    show.save("more-time")?;
    show.click("Give 15 minutes");
    show.wait(A_MOMENT);
    show.look_at("Kira Tanaka", |look| look.save("time-limit-student"))?;
    show.click("Rules…");
    show.click("End the rules");
    show.wait(A_MOMENT);
    show.escape();
    Ok(())
}

fn record(show: &Show) -> Done {
    record_three(show, || {
        show.save("record")?;
        show.look_at("Dev Patel", |look| look.save("record-student"))?;
        show.wait(Duration::from_secs(6));
        show.with_control("2");
        show.save("record-grid")?;
        show.with_control("1");
        Ok(())
    })
}

/// Records three students, and does something in the meantime.
fn record_three(show: &Show, meanwhile: impl FnOnce() -> Done) -> Done {
    show.click("Dev Patel");
    show.main().holding(Key::Control, |_| {
        ["Amira Khan", "Ben Otieno"].iter().for_each(|name| show.click(name));
    });
    show.click("Record");
    show.until("their screens are recorded", || show.desks().iter().any(is_recorded));
    meanwhile()?;
    show.click("Recording 3 screens");
    show.click("Stop recording");
    show.escape();
    show.escape();
    show.recorded.set(true);
    Ok(())
}

fn is_recorded(desk: &DeskView) -> bool {
    desk.tape == TapeState::Running
}

fn recordings(show: &Show) -> Done {
    if !show.recorded.get() {
        record_three(show, || {
            show.wait(Duration::from_secs(8));
            Ok(())
        })?;
    }
    // One is still being made.
    show.click("Grace Lin");
    show.click("Record");
    show.until("the screen is recorded", || show.desks().iter().any(is_recorded));
    show.wait(Duration::from_secs(3));
    show.dialog(SheetKind::Recordings);
    show.save("recordings")?;
    show.play("Dev Patel", |player| {
        player.jump_to_the_middle();
        player.at(r"C:\Users\Ms Okonkwo\Videos\Roomwright");
        player.save("watch-recording")?;
        player.colours(ColorScheme::Dark);
        player.save("watch-recording-dark")
    })?;
    show.choose_recording("Amira Khan");
    show.click("Delete…");
    show.save("recordings-delete")?;
    show.colours(ColorScheme::Dark);
    show.save("recordings-dark")?;
    show.colours(ColorScheme::Light);
    show.click("Keep");
    show.click("Stop recording");
    show.escape();
    show.escape();
    Ok(())
}

fn storage(show: &Show) -> Done {
    let kind = "Send recordings to";
    let fill = |label: &str, text: &str| {
        show.click(label);
        show.type_text(text);
    };
    show.dialog(SheetKind::Storage);
    show.save("storage-off")?;
    show.pick(kind, 1);
    fill("Address", "s3.eu-west-2.amazonaws.com");
    fill("Bucket", "hill-school-recordings");
    fill("Folder in the bucket", "Room 4");
    fill("Access key ID", "HILLSCHOOLROOM4");
    fill("Secret access key", "not a real secret, only dots");
    show.save("storage")?;
    show.colours(ColorScheme::Dark);
    show.save("storage-dark")?;
    show.colours(ColorScheme::Light);
    show.pick(kind, 5);
    let window = show.window();
    window.set_storage_form(StorageForm {
        address: "files.hillschool.example".into(),
        user: "room4".into(),
        folder: "Recordings".into(),
        way_in: 1,
        key_file: r"C:\Users\Ms Okonkwo\.ssh\room4".into(),
        server_key: "SHA256:q3Zf0nWbqV1kXo7uRr5cYd2TgLs8Hh4JmPp6AaEeIiU".into(),
        ..window.get_storage_form()
    });
    show.save("storage-sftp")?;
    show.click("Cancel");
    show.click("Cancel");

    // The storage itself is a made-up one on this PC.
    let server = show.storage(Some(8))?;
    server.refuse(403);
    show.dialog(SheetKind::Recordings);
    for row in 0..4 {
        window.invoke_choose_recording(row);
    }
    show.click("Send to storage");
    show.until("there is a problem", || window.get_storage_warns());
    show.wait(TOAST);
    show.save("recordings-storage-problem")?;
    server.accept();
    show.click("Try again now");
    let count = |state: StoreState| {
        window.get_recordings().iter().filter(|row| row.stored == state).count()
    };
    show.until("one is there and one on its way", || {
        count(StoreState::There) > 0 && count(StoreState::Going) > 0
    });
    show.wait(Duration::from_millis(1_200));
    show.save("recordings-storage")?;
    show.no_storage()?;
    show.escape();
    Ok(())
}

fn events(show: &Show) -> Done {
    let server = show.events()?;
    show.menu("Events for other systems…");
    let window = show.window();
    show.until("something has been told", || {
        window.get_events_now().starts_with("The last event was told")
    });
    window.set_events_form(EventsForm {
        address: "https://events.hillschool.example/room-4".into(),
        ..window.get_events_form()
    });
    show.save("events")?;
    show.colours(ColorScheme::Dark);
    show.save("events-dark")?;
    show.colours(ColorScheme::Light);
    server.refuse(503);
    show.no_events()?;
    show.escape();
    Ok(())
}

/// Two consoles that share what happened, as if the database were the school's.
fn history(show: &Show) -> Done {
    let window = show.window();
    // Only a person can tell whether this is the right server.
    show.unknown_server("db.hillschool.example")?;
    show.menu("Shared history…");
    show.click("Share the history with other consoles");
    show.click("This is the right server");
    window.set_problem(
        "Is this the right server? Here is its fingerprint, because this PC doesn't know who \
         made the server's certificate."
            .into(),
    );
    show.save("history-certificate")?;
    show.escape();

    let _database = show.history()?;
    show.menu("Shared history…");
    let ours = HistoryForm { address: "db.hillschool.example".into(), ..window.get_history_form() };
    window.set_history_form(ours);
    window.set_history_password(true);
    show.until("everything is there", || {
        window.get_history_now().starts_with("Everything is there")
    });
    show.save("history")?;
    show.colours(ColorScheme::Dark);
    show.save("history-dark")?;
    show.colours(ColorScheme::Light);
    show.escape();

    show.menu("Action log…");
    window.set_action_log_from(1);
    window.invoke_action_log_other_from();
    show.until("they have been read", || !window.get_action_log_busy());
    show.save("action-log-everyone")?;
    show.escape();
    show.reports(|reports| {
        reports.everywhere(true);
        reports.ask("Programs", "By PC", "Last 30 days", "art room");
        reports.save("reports-everyone")?;
        reports.everywhere(false);
        Ok(())
    })?;
    show.no_history()
}

fn reports(show: &Show) -> Done {
    show.reports(|reports| {
        // Everything of the last two weeks, however many holidays there were.
        reports.ask("Programs", "By program", "Last 30 days", "");
        reports.save("reports-programs")?;
        reports.colours(ColorScheme::Dark);
        reports.save("reports-programs-dark")?;
        reports.colours(ColorScheme::Light);
        reports.ask("Programs", "By student", "Last 30 days", "star hopper");
        reports.save("reports-looked-for")?;
        reports.ask("Websites", "By page", "Last 30 days", "");
        reports.save("reports-pages")?;
        reports.ask("Websites", "One by one", "Last 30 days", "");
        reports.save("reports-one-by-one")?;
        reports.ask("Time at the PC", "By day", "Last 30 days", "");
        reports.save("reports-days")?;
        reports.point_at_the_chart();
        reports.save("reports-day")?;
        reports.colours(ColorScheme::Dark);
        reports.save("reports-days-dark")?;
        reports.colours(ColorScheme::Light);
        reports.ask("Programs", "By program", "Yesterday", "nothing like this");
        reports.save("reports-empty")?;
        reports.choose_notes();
        reports.save("reports-notes")
    })
}

fn how_to_record(show: &Show) -> Done {
    show.dialog(SheetKind::RecordSettings);
    show.window().set_record_folder(r"C:\Users\Ms Okonkwo\Videos\Roomwright".into());
    show.save("how-to-record")?;
    show.click("When");
    show.save("how-to-record-when")?;
    show.click("At certain times");
    show.save("how-to-record-times")?;
    show.colours(ColorScheme::Dark);
    show.save("how-to-record-times-dark")?;
    show.colours(ColorScheme::Light);
    show.click("Always");
    show.save("how-to-record-always")?;
    show.click("Files");
    show.save("how-to-record-files")?;
    show.click("Begin a new file after");
    show.click("Encrypt recordings");
    show.click("Password for recordings");
    show.type_text("river");
    show.click("Save");
    show.save("how-to-record-password")?;
    show.escape();
    show.escape();
    Ok(())
}

fn write_rules(show: &Show) -> Done {
    show.click("Rules…");
    show.click("Change Exam…");
    for tab in ["Programs", "Websites", "The PC", "Time limit", "When"] {
        show.click(tab);
        show.save(&format!("write-rules-{}", tab.to_lowercase().replace(' ', "-")))?;
    }
    show.click("At certain times of the week");
    show.click("Another time");
    show.save("write-rules-times")?;
    show.colours(ColorScheme::Dark);
    show.save("write-rules-times-dark")?;
    show.colours(ColorScheme::Light);
    show.escape();
    show.save("write-rules-leaving")?;
    show.escape();

    show.click("Rules…");
    show.click("New rules…");
    show.type_text("Project week");
    show.save("write-rules-new")?;
    show.click("All except these");
    show.click("Choose from what is open…");
    show.wait(A_MOMENT);
    show.pick("Add one that is open", 1);
    show.click("Add from a file…");
    show.save("write-rules-list")?;
    show.click("Websites");
    show.click("Only these");
    show.click("Websites, one on each line");
    show.type_text("atlas.example\nrivers.example/photos");
    show.click("Also blocked: words in the title");
    show.type_text("game\nquiz");
    show.pick("A blocked page", 1);
    show.click("What the notice says");
    show.with_control("a");
    show.type_text("Back to the rivers, please!");
    show.save("write-rules-pages")?;
    show.colours(ColorScheme::Dark);
    show.save("write-rules-pages-dark")?;
    show.colours(ColorScheme::Light);
    show.click("Time limit");
    show.click("Limit how long each student can use the PC in a day");
    show.click("Minutes a day");
    show.type_text("x");
    show.click("Save");
    show.save("write-rules-wrong")?;
    // The first one warns, the second leaves the editor, and the third its list.
    (0..3).for_each(|_| show.escape());
    Ok(())
}

fn pc_report(show: &Show) -> Done {
    show.escape();
    show.menu("PC report…");
    show.wait(A_MOMENT);
    show.save("pc-report")?;
    show.colours(ColorScheme::Dark);
    show.save("pc-report-dark")?;
    show.colours(ColorScheme::Light);
    show.click("Programs");
    show.save("pc-report-programs")?;
    show.click("Network");
    show.save("pc-report-network")?;
    show.click("Accounts");
    show.save("pc-report-accounts")?;
    show.escape();
    show.click("Ella Novak");
    show.click("PC report…");
    show.wait(A_MOMENT);
    show.save("pc-report-one")?;
    show.click("Network");
    show.save("pc-report-one-network")?;
    show.escape();
    show.escape();
    Ok(())
}

fn power(show: &Show) -> Done {
    show.click("Power…");
    show.save("power")?;
    show.click("How long students see a countdown first");
    show.save("power-wait")?;
    show.escape();
    show.click("Shut down");
    show.wait(A_MOMENT);
    show.save("leaving")?;
    show.colours(ColorScheme::Dark);
    show.save("leaving-dark")?;
    show.colours(ColorScheme::Light);
    show.look_at("Amira Khan", |look| look.save("leaving-student"))?;
    show.click("Call it off");
    show.escape();

    show.main().holding(Key::Control, |_| {
        ["Amira Khan", "Ben Otieno"].iter().for_each(|name| show.click(name));
    });
    show.click("Power…");
    show.main().key(Key::Tab);
    show.save("power-two")?;
    // The first in the list is "No countdown".
    show.click("How long students see a countdown first");
    show.main().key(Key::Escape);
    (0..2).for_each(|_| show.main().key(Key::UpArrow));
    show.click("Shut down");
    show.until("both are off", || show.sees("Wake 2 PCs"));
    show.save("asleep")?;
    show.click("Wake 2 PCs");
    show.wait(A_MOMENT);
    show.save("waking")?;
    show.escape();

    show.click("Grace Lin");
    show.click("Power…");
    show.click("Lock Windows");
    show.click("How long students see a countdown first");
    show.main().key(Key::Escape);
    (0..2).for_each(|_| show.main().key(Key::UpArrow));
    show.click("Lock Windows");
    show.until("nobody can look", || show.sees("Sign-in screen"));
    show.save("locked-windows")?;
    show.escape();
    Ok(())
}

fn command_line(show: &Show) -> Done {
    show.click("Dev Patel");
    show.save("command-line-button")?;
    show.command_line(|line| {
        line.run("whoami");
        line.run("cd documents");
        line.run("dir");
        line.run("tasklist");
        line.type_text("echo Remember to save");
        line.save("command-line")?;
        line.colours(ColorScheme::Dark);
        line.save("command-line-dark")?;
        line.colours(ColorScheme::Light);
        line.run("");
        line.run("count 40");
        line.run("star-hopper");
        line.save("command-line-long")?;
        line.mark_all();
        line.save("command-line-marked")?;
        line.click("PowerShell");
        line.run("help");
        line.paste("md Rivers\ncd Rivers\ndir\n");
        line.save("command-line-paste")?;
        line.click("Don't paste");
        line.run("exit");
        line.save("command-line-over")
    })?;
    show.save("command-line-board")?;
    show.escape();
    Ok(())
}

/// Names, groups and the seating plan.
fn places(show: &Show) -> Done {
    show.click("Ella Novak");
    show.click("Rename…");
    show.save("rename")?;
    show.escape();
    show.click("Move to a group…");
    show.save("regroup")?;
    show.escape();
    show.window().invoke_ask_for_names();
    show.until("the list is on show", || show.window().get_sheet() == SheetKind::Names);
    show.save("names")?;
    show.escape();
    show.dialog(SheetKind::Remove);
    show.save("remove")?;
    show.escape();
    show.click("Arrange desks");
    show.save("arranging")?;
    show.click("Finish arranging desks");
    show.escape();
    Ok(())
}

/// Students who work on a server over Remote Desktop.
fn library(show: &Show) -> Done {
    show.library(|show| {
        show.click("amira.khan");
        show.save("library")?;
        show.colours(ColorScheme::Dark);
        show.save("library-dark")?;
        show.colours(ColorScheme::Light);
        show.escape();
        Ok(())
    })
}

/// Several teachers at one PC. Nobody else gets in once this scene is over, so it
/// comes last.
fn teachers(show: &Show) -> Done {
    show.dialog(SheetKind::Teachers);
    show.save("teachers-one")?;
    show.escape();
    show.colleagues()?;
    show.dialog(SheetKind::Teachers);
    show.save("teachers")?;
    show.click("New password for Ms Okonkwo");
    show.save("teachers-password")?;
    show.click("Set a password for Dr Adler");
    show.save("teachers-password-colleague")?;
    show.click("Remove Dr Adler");
    show.save("teachers-remove")?;
    show.click("Add a teacher…");
    show.save("teachers-add")?;
    show.colours(ColorScheme::Dark);
    show.save("teachers-add-dark")?;
    show.colours(ColorScheme::Light);
    show.escape();
    show.sign_in(3, |door| {
        door.save("sign-in")?;
        door.click("Dr Adler");
        door.save("sign-in-open")?;
        door.click("Mr Lind");
        door.type_text("blue whale");
        door.click("Open");
        show.wait(Duration::from_millis(300));
        door.save("sign-in-wrong")?;
        door.colours(ColorScheme::Dark);
        door.save("sign-in-dark")
    })?;
    show.sign_in(1, |door| {
        door.save("sign-in-alone")?;
        door.type_text("blue whale");
        door.click("Open");
        show.wait(Duration::from_millis(300));
        door.save("sign-in-alone-wrong")
    })
}

fn settings(show: &Show) -> Done {
    for (menu, name) in
        [("Settings…", "settings"), ("Action log…", "action-log"), ("About Roomwright", "about")]
    {
        show.menu(menu);
        show.wait(Duration::from_millis(300));
        show.save(name)?;
        show.escape();
    }
    assert!(show.desks().iter().any(|desk| desk.state == DeskState::Live));
    Ok(())
}

/// The enrolment file is on a stick, and the first PCs have been set up with it.
fn add_pcs(show: &Show) -> Done {
    show.menu("Add student PCs…");
    show.wait(Duration::from_millis(300));
    show.save("add-pcs")?;
    let window = show.window();
    window.set_saved_to("E:\\Hill Road School.rwenrol".into());
    let new = [("LAB-25", 31), ("LAB-26", 32), ("LAB-27", 35), ("LAB-28", 36)];
    let found = new.map(|(name, last)| FoundPc {
        name: name.into(),
        address: format!("10.0.4.{last}:47800").as_str().into(),
    });
    window.set_found(ModelRc::from(found));
    show.wait(Duration::from_millis(300));
    show.save("add-pcs-found")?;
    window.set_found(ModelRc::default());
    window.set_saved_to("".into());
    show.escape();
    Ok(())
}
