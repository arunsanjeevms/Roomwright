//! Draws the student's windows with made-up teachers, for the guide and for
//! spotting visual changes.
//!
//! Usage: `cargo run --example student-shots -- <folder> [scale]`

use std::{error::Error, fs, path::PathBuf, rc::Rc, time::Duration};

use jiff::{SignedDuration, Timestamp};
use roomwright_student::{OnlyDrawn, SceneInbox, StudentWindows, ui};
use rw_media::{TestPattern, camera::Portrait};
use rw_proto::{
    Blocked, Letter, LetterKind, MessageId, PowerAction, ScreenState, ShareOptions, SiteDetail,
    StreamId, UsageSettings,
};
use rw_student::{
    CameraHere, CameraStage, Deed, Ending, EyesUp, Leaving, News, NotesShown, Received, Refused,
    RulesShown, Scene, SharedScreen, Showing, SoundLimit, TimeLeft, VoiceHere, VoiceStage,
};
use rw_ui::offscreen::Stage;
use slint::{Global, language::ColorScheme};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().ok_or("which folder?")?);
    let scale: f32 = args.next().map_or(Ok(1.0), |scale| scale.parse())?;
    let stage = Stage::set_up()?;
    let inbox = SceneInbox::new(|| ());
    let windows: Rc<StudentWindows> =
        StudentWindows::new("LAB-07", inbox.clone(), Box::new(OnlyDrawn), Rc::new(|_| ()))?;
    let portrait = Portrait::new(4, 640, 480).at(Duration::ZERO);
    let show = |change: &dyn Fn(&mut Scene)| {
        let mut scene = Scene::default();
        scene.watching.connected = vec!["Mr Lind".into(), "Ms Okonkwo".into()];
        scene.watching.on_wall = vec!["Mr Lind".into(), "Ms Okonkwo".into()];
        change(&mut scene);
        inbox.put(scene);
        windows.update();
    };
    let letter = |text: &str, kind| Received {
        from: "Ms Okonkwo".into(),
        can_close: true,
        letter: Letter { id: MessageId(text.len() as u64), text: text.into(), kind },
    };
    for (scheme, theme) in [(ColorScheme::Light, "light"), (ColorScheme::Dark, "dark")] {
        ui::Theme::get(windows.panel()).invoke_choose(scheme);
        ui::Theme::get(windows.banner()).invoke_choose(scheme);
        ui::Theme::get(windows.call()).invoke_choose(scheme);
        ui::Theme::get(windows.camera()).invoke_choose(scheme);
        ui::Theme::get(windows.letter()).invoke_choose(scheme);
        ui::Theme::get(windows.shared()).invoke_choose(scheme);
        ui::Theme::get(windows.notes()).invoke_choose(scheme);
        ui::Theme::get(windows.more_time()).invoke_choose(scheme);
        let file = |name: &str| folder.join(format!("student-{name}-{theme}.png"));

        show(&|scene| scene.watching.close_up = vec!["Ms Okonkwo".into()]);
        stage.show(windows.panel(), 400.0, 440.0, scale)?.save(&file("panel"))?;
        stage.show(windows.banner(), 344.0, 38.0, scale)?.save(&file("banner-looking"))?;
        show(&|scene| scene.locked_by = Some("Ms Okonkwo".into()));
        stage.show(windows.banner(), 400.0, 38.0, scale)?.save(&file("banner-locked"))?;
        show(&|scene| {
            scene.watching.command_line = vec!["Ms Okonkwo".into()];
            scene.watching.on_wall = vec!["Mr Lind".into()];
        });
        stage.show(windows.panel(), 400.0, 440.0, scale)?.save(&file("panel-command-line"))?;
        stage.show(windows.banner(), 460.0, 38.0, scale)?.save(&file("banner-command-line"))?;

        let voice = |stage, is_recorded| {
            show(&|scene| {
                scene.voice = Some(VoiceHere { from: "Ms Okonkwo".into(), stage, is_recorded });
            });
        };
        let call = |name: &str| -> Result<(), Box<dyn Error>> {
            let height = windows.call().get_wanted_height();
            let call = stage.show(windows.call(), 400.0, height, scale)?;
            // The colours of a button change slowly.
            stage.wait(Duration::from_millis(300));
            call.save(&file(name))
        };
        voice(VoiceStage::Speech, false);
        stage.show(windows.banner(), 280.0, 38.0, scale)?.save(&file("banner-speaking"))?;
        voice(VoiceStage::Ringing, false);
        call("call")?;
        voice(VoiceStage::Talking, false);
        call("talking")?;
        stage.show(windows.banner(), 440.0, 38.0, scale)?.save(&file("banner-talking"))?;
        voice(VoiceStage::Talking, true);
        call("talking-recorded")?;

        let camera = |name: &str, step, trouble: Option<&str>| -> Result<(), Box<dyn Error>> {
            let trouble = trouble.map(str::to_owned);
            show(&|scene| {
                let trouble = trouble.clone();
                scene.camera = Some(CameraHere { from: "Ms Okonkwo".into(), stage: step, trouble });
            });
            inbox.put_own(&portrait);
            windows.update();
            let width = if step == CameraStage::On { 272.0 } else { 400.0 };
            let height = windows.camera().get_wanted_height();
            let window = stage.show(windows.camera(), width, height, scale)?;
            stage.wait(Duration::from_millis(300));
            window.save(&file(name))
        };
        camera("camera-asked", CameraStage::Asked, None)?;
        camera("camera-on", CameraStage::On, None)?;
        stage.show(windows.banner(), 420.0, 38.0, scale)?.save(&file("banner-camera"))?;
        let trouble = "another program is using the camera.";
        camera("camera-trouble", CameraStage::On, Some(trouble))?;

        let leaving = |action, seconds| {
            let at = Timestamp::now() + SignedDuration::from_secs(seconds);
            Some(Leaving { from: "Ms Okonkwo".into(), action, at })
        };
        let notes = |name: &str| -> Result<(), Box<dyn Error>> {
            let height = windows.notes().get_wanted_height();
            stage.show(windows.notes(), 380.0, height, scale)?.save(&file(name))
        };
        show(&|scene| scene.leaving = leaving(PowerAction::ShutDown, 45));
        notes("countdown")?;
        show(&|scene| scene.leaving = leaving(PowerAction::SignOut, 8));
        notes("countdown-urgent")?;
        show(&|_| ());
        for deed in [
            Deed::Opened("https://atlas.example/rivers".into()),
            Deed::Closing("Writer".into()),
            Deed::SetVolume(40),
        ] {
            inbox.tell(News { from: "Ms Okonkwo".into(), deed });
        }
        windows.update();
        notes("notes")?;
        show(&|scene| {
            scene.watching.on_wall = vec!["Ms Okonkwo".into()];
            scene.sound = Some(SoundLimit { from: "Ms Okonkwo".into(), loudest: 30 });
        });
        stage.show(windows.panel(), 400.0, 560.0, scale)?.save(&file("panel-lately"))?;
        windows.tick_at(Timestamp::now() + SignedDuration::from_secs(60));

        let left = |minutes| TimeLeft { minutes, can_extend: true, ..TimeLeft::default() };
        show(&|scene| {
            scene.watching.on_wall = vec!["Ms Okonkwo".into()];
            scene.time = Some(left(35));
            scene.rules = Some(RulesShown {
                from: "Ms Okonkwo".into(),
                name: "Geography exam".into(),
                lines: [
                    "Only 3 websites are available",
                    "2 apps are blocked",
                    "USB drives are blocked",
                    "Printing is turned off",
                ]
                .map(String::from)
                .to_vec(),
                until: None,
            });
        });
        stage.show(windows.panel(), 400.0, 560.0, scale)?.save(&file("panel-rules"))?;
        let kept = UsageSettings {
            programs: true,
            sites: SiteDetail::Names,
            processes: true,
            keep_days: 30,
        };
        show(&|scene| {
            scene.notes = Some(NotesShown {
                from: "Ms Okonkwo".into(),
                settings: kept,
                readers: vec!["Mr Lind".into(), "Ms Okonkwo".into()],
            });
        });
        stage.show(windows.panel(), 400.0, 560.0, scale)?.save(&file("panel-notes"))?;
        show(&|_| ());
        inbox.tell(News { from: "Ms Okonkwo".into(), deed: Deed::KeepsNotes(kept) });
        windows.update();
        notes("keeps-notes")?;

        show(&|scene| scene.time = Some(left(4)));
        for deed in [
            Deed::LeftPage {
                what: Blocked::Site("starhopper.example".into()),
                text: Some("This website isn't available right now.".into()),
            },
            Deed::StoppingProgram { name: "Star Hopper".into(), seconds: 60 },
        ] {
            inbox.tell(News { from: "Ms Okonkwo".into(), deed });
        }
        windows.update();
        notes("time-short")?;
        windows.tick_at(Timestamp::now() + SignedDuration::from_secs(60));
        let ending = |time: &mut TimeLeft| {
            let at = Timestamp::now() + SignedDuration::from_secs(45);
            time.ending = Some(Ending { action: PowerAction::SignOut, at });
        };
        show(&|scene| ending(scene.time.insert(left(0))));
        notes("time-up")?;
        windows.panel().invoke_more_time();
        windows.more_time().set_password("chalk dust".into());
        let more_time = |name: &str| -> Result<(), Box<dyn Error>> {
            let window = windows.more_time();
            // The reason for a refusal only takes up room once it has been drawn.
            stage.show(window, 420.0, window.get_wanted_height(), scale)?;
            stage.show(window, 420.0, window.get_wanted_height(), scale)?.save(&file(name))
        };
        more_time("more-time")?;
        windows.more_time().invoke_give();
        show(&|scene| {
            let refused = Some(Refused { number: 1, reason: "That isn't the password".into() });
            ending(scene.time.insert(TimeLeft { refused, ..left(0) }));
        });
        more_time("more-time-refused")?;

        let message = LetterKind::Message { keep_open: false, lock_input: false };
        let text = "Five more minutes. Save your map as Rivers and your name.";
        show(&|scene| scene.letters = vec![letter(text, message.clone())]);
        let height = windows.letter().get_wanted_height();
        stage.show(windows.letter(), 480.0, height, scale)?.save(&file("message"))?;
        let choices = ["Evaporation", "Condensation", "Precipitation"].map(String::from).to_vec();
        let question = LetterKind::Question { choices, several: false, own_words: true };
        show(&|scene| {
            scene.letters = vec![letter("Which step makes clouds?", question.clone())];
        });
        windows.letter().invoke_pick(1);
        stage.show(windows.letter(), 480.0, 460.0, scale)?.save(&file("question"))?;

        show(&|scene| scene.watching.for_class = vec!["Ms Okonkwo".into()]);
        stage.show(windows.banner(), 384.0, 38.0, scale)?.save(&file("banner-class"))?;
        let screen = TestPattern::new(3, 1280, 800).frame_at(0);
        let shared = |can_close: bool, can_control: bool| {
            let whose = (!can_control).then(|| "Amira Khan".to_owned());
            show(&|scene| {
                let options = ShareOptions {
                    offer: 1,
                    stream: StreamId(1000),
                    whose: whose.clone(),
                    full_screen: false,
                    can_close,
                    can_save: true,
                    lock_input: false,
                    can_control,
                };
                scene.shared = Some(SharedScreen { from: "Ms Okonkwo".into(), options });
            });
        };
        let shows = |showing: Showing<'_>| {
            inbox.put_view(StreamId(1000), showing.into());
            windows.update();
        };
        let draw = |name: &str| -> Result<(), Box<dyn Error>> {
            stage.show(windows.shared(), 960.0, 640.0, scale)?.save(&file(name))?;
            Ok(())
        };
        // Another scaling gives the made-up screen other edges.
        let has_picture =
            |name: &str| fs::write(file(name).with_extension("txt"), "moves 0 48 960 592");
        shared(true, false);
        draw("shared-waiting")?;
        shows(Showing::Picture(&screen));
        draw("shared")?;
        has_picture("shared")?;
        shared(false, true);
        draw("shared-turn")?;
        has_picture("shared-turn")?;
        shows(Showing::Paused(ScreenState::Protected));
        draw("shared-paused")?;
    }
    show(&|scene| {
        scene.eyes_up =
            Some(EyesUp { from: "Ms Okonkwo".into(), text: "Look at the globe, please".into() });
    });
    for cover in windows.covers() {
        stage.show(&cover, 1280.0, 720.0, scale)?.save(&folder.join("student-eyes-up.png"))?;
    }
    Ok(())
}
