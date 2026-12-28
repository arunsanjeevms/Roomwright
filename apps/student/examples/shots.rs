//! Draws the student's windows with made-up teachers, for the guide and for
//! spotting visual changes. Usage: `shots <folder> [scale]`.

use std::{error::Error, path::PathBuf, rc::Rc};

use roomwright_student::{OnlyDrawn, SceneInbox, StudentWindows, ui};
use rw_media::TestPattern;
use rw_proto::{Letter, LetterKind, MessageId, ScreenState, ShareOptions, StreamId};
use rw_student::{EyesUp, Received, Scene, SharedScreen, Showing};
use rw_ui::offscreen::Stage;
use slint::{ComponentHandle, Global, language::ColorScheme};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().ok_or("which folder?")?);
    let scale: f32 = args.next().map_or(Ok(1.0), |scale| scale.parse())?;
    let stage = Stage::set_up()?;
    let inbox = SceneInbox::new(|| ());
    let windows: Rc<StudentWindows> =
        StudentWindows::new("LAB-07", inbox.clone(), Box::new(OnlyDrawn), Rc::new(|_| ()))?;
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
        ui::Theme::get(windows.letter()).invoke_choose(scheme);
        ui::Theme::get(windows.shared()).invoke_choose(scheme);
        let file = |name: &str| folder.join(format!("student-{name}-{theme}.png"));

        show(&|scene| scene.watching.close_up = vec!["Ms Okonkwo".into()]);
        stage.show(windows.panel(), 400.0, 440.0, scale)?.save(&file("panel"))?;
        stage.show(windows.banner(), 344.0, 38.0, scale)?.save(&file("banner-looking"))?;
        show(&|scene| scene.locked_by = Some("Ms Okonkwo".into()));
        stage.show(windows.banner(), 400.0, 38.0, scale)?.save(&file("banner-locked"))?;

        let message = LetterKind::Message { keep_open: false, lock_input: false };
        let text = "Five more minutes. Save your map as Rivers and your name.";
        show(&|scene| scene.letters = vec![letter(text, message.clone())]);
        let height = windows.letter().window().size().height as f32;
        stage.show(windows.letter(), 480.0, height.max(210.0), scale)?.save(&file("message"))?;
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
            stage.show(windows.shared(), 960.0, 640.0, scale)?.save(&file(name))
        };
        shared(true, false);
        draw("shared-waiting")?;
        shows(Showing::Picture(&screen));
        draw("shared")?;
        shared(false, true);
        draw("shared-turn")?;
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
