//! What is on the made-up teacher's own screen: a slide about the lesson.

use std::{error::Error, path::Path, sync::Arc, time::Duration};

use roomwright_console::{own_screen::OwnScreen, ui::ShareStrip};
use rw_console::OpenScreen;
use rw_media::{CaptureError, Frame, Grab, ScreenSource};
use rw_proto::{InputEvent, MonitorChoice, MonitorInfo};
use rw_ui::offscreen::{Canvas, Stage};
use slint::{PlatformError, Window};

const SIZE: (u32, u32) = (1280, 800);

slint::slint! {
    #[edition = "1.19"]

    component Step inherits HorizontalLayout {
        in property <string> number;
        in property <string> name;
        in property <string> what;
        in property <color> tone;
        spacing: 22px;

        VerticalLayout {
            alignment: start;
            Rectangle {
                width: 54px;
                height: 54px;
                border-radius: 27px;
                background: root.tone;
                Text { text: root.number; color: white; font-size: 28px; font-weight: 700; }
            }
        }

        VerticalLayout {
            spacing: 4px;
            Text { text: root.name; color: #16324a; font-size: 28px; font-weight: 700; }
            Text { width: 400px; text: root.what; color: #40566a; font-size: 22px; wrap: word-wrap; }
        }
    }

    component Ball inherits Rectangle {
        in property <length> size;
        width: root.size;
        height: root.size;
        border-radius: root.size / 2;
    }

    export component Slide inherits Window {
        default-font-family: "Atkinson Hyperlegible Next";
        background: #fbfcfd;

        Text { x: 72px; y: 58px; text: "Where does rain come from?"; color: #16324a; font-size: 56px; font-weight: 700; }

        VerticalLayout {
            x: 72px;
            y: 186px;
            alignment: start;
            spacing: 38px;
            Step { number: "1"; name: "Evaporation"; what: "The sun warms the sea. Water rises into the air as vapour."; tone: #d9822b; }
            Step { number: "2"; name: "Condensation"; what: "High up it is cold. The vapour turns into tiny drops: a cloud."; tone: #2f7dc4; }
            Step { number: "3"; name: "Precipitation"; what: "The drops join until they are heavy, and fall as rain or snow."; tone: #1d8a68; }
        }

        Rectangle {
            x: 632px;
            y: 176px;
            width: 576px;
            height: 520px;
            border-radius: 18px;
            background: @linear-gradient(180deg, #9fd0f2 0%, #e4f3fb 72%);
            clip: true;

            Ball { x: 60px; y: 48px; size: 104px; background: #f9c74f; }

            Ball { x: 262px; y: 366px; size: 420px; background: #63a87b; }
            Ball { x: 400px; y: 326px; size: 420px; background: #4b9068; }

            for drop in 9: Rectangle {
                x: 306px + drop * 24px;
                y: 252px + mod(drop * 34, 78) * 1px;
                width: 5px;
                height: 26px;
                border-radius: 2.5px;
                background: #2f7dc4;
            }

            Ball { x: 270px; y: 120px; size: 104px; background: white; }
            Ball { x: 330px; y: 72px; size: 142px; background: white; }
            Ball { x: 424px; y: 108px; size: 112px; background: white; }
            Rectangle { x: 300px; y: 160px; width: 206px; height: 64px; border-radius: 32px; background: white; }

            Rectangle { y: 428px; height: 92px; background: @linear-gradient(180deg, #3f95d8 0%, #1f6bb0 100%); }

            for bubble in 12: Ball {
                property <int> stream: mod(bubble, 3);
                property <int> height-up: floor(bubble / 3);
                x: 66px + self.stream * 58px + mod(self.height-up, 2) * 16px;
                y: 386px - self.height-up * 52px + self.stream * 9px;
                size: 26px - self.height-up * 4px;
                background: #ffffff;
                opacity: 0.95 - self.height-up * 0.2;
            }
        }

        Text { x: 72px; y: 728px; text: "Hill Road School · Year 8 · Water"; color: #6b7f90; font-size: 20px; }
    }
}

/// The slide as a screen capture.
struct Still(Arc<Frame>, bool);

impl ScreenSource for Still {
    fn monitors(&mut self) -> Result<Vec<MonitorInfo>, CaptureError> {
        Ok(monitors())
    }

    fn next_frame(
        &mut self,
        _choice: MonitorChoice,
        timeout: Duration,
    ) -> Result<Grab, CaptureError> {
        if std::mem::replace(&mut self.1, true) {
            std::thread::sleep(timeout);
            return Ok(Grab::Unchanged);
        }
        Ok(Grab::Frame(Frame::clone(&self.0)))
    }
}

fn monitors() -> Vec<MonitorInfo> {
    let monitor = |number: i32| MonitorInfo {
        name: format!("Monitor {}", number + 1),
        left: number * SIZE.0 as i32,
        top: 0,
        width: SIZE.0,
        height: SIZE.1,
        primary: number == 0,
    };
    (0..2).map(monitor).collect()
}

/// The slide as a picture that can be handed out.
pub fn save(stage: &Stage, file: &Path) -> Result<(), Box<dyn Error>> {
    let slide = Slide::new()?;
    stage.show(&slide, SIZE.0 as f32, SIZE.1 as f32, 1.0)?.save(file)
}

pub struct MadeUpScreen(Arc<Frame>);

impl MadeUpScreen {
    pub fn new(stage: &Stage) -> Result<Self, Box<dyn Error>> {
        let slide = Slide::new()?;
        let mut canvas = Canvas::new(SIZE.0, SIZE.1);
        canvas.draw(stage, &slide, (0, 0), (SIZE.0 as f32, SIZE.1 as f32))?;
        let frame = Frame { width: SIZE.0, height: SIZE.1, pixels: canvas.to_bgra() };
        Ok(Self(Arc::new(frame)))
    }
}

impl OwnScreen for MadeUpScreen {
    fn open(&self) -> OpenScreen {
        let slide = Arc::clone(&self.0);
        Arc::new(move || Ok(Box::new(Still(Arc::clone(&slide), false))))
    }

    fn monitors(&self) -> Vec<MonitorInfo> {
        monitors()
    }

    fn keep_out(&self, _window: &Window, _out: bool) {}

    fn strip(&self) -> Result<ShareStrip, PlatformError> {
        ShareStrip::new()
    }

    fn place_strip(&self, _strip: &ShareStrip, _choice: MonitorChoice) {}

    fn input(&self, _event: InputEvent, _choice: MonitorChoice) {}
}
