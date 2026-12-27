//! Simulated student screens for pictures of the console. The content is made
//! up, and nothing here is part of the product.

use rw_ui::offscreen::Stage;
use slint::{ComponentHandle, Image, PlatformError};

slint::slint! {
    #[edition = "1.19"]
    export enum Kind { essay, web, sheet, code, paint, game, maths, desktop }

    component Bar inherits Rectangle {
        in property <string> title;
        in property <color> tone: #2b579a;
        x: 0px; y: 0px;
        width: 100%; height: 34px;
        background: root.tone;
        Text { x: 14px; text: root.title; color: white; font-size: 15px; }
        Rectangle { x: parent.width - 34px; width: 14px; height: 14px; border-width: 2px; border-color: white; }
    }

    component Lines inherits Rectangle {
        in property <[float]> widths;
        in property <color> tone: #4a4f55;
        in property <length> gap: 21px;
        for part[index] in root.widths: Rectangle {
            x: 0px; y: index * root.gap;
            width: root.width * part; height: 7px;
            border-radius: 3px;
            background: root.tone.with-alpha(0.55);
        }
    }

    export component Screen inherits Window {
        in property <Kind> kind;
        in property <int> variant;
        in property <string> heading;
        width: 960px; height: 600px;
        background: #dfe4e8;
        default-font-family: "Atkinson Hyperlegible Next";

        if root.kind == Kind.essay: Rectangle {
            background: #e7eaee;
            Bar { title: root.heading + " – Writer"; tone: #2f6d4f; }
            Rectangle { y: 34px; height: 52px; background: #f8f9fa;
                for i in 14: Rectangle { x: 16px + i * 38px; width: 24px; height: 24px; border-radius: 4px; background: mod(i, 4) == 0 ? #cfe3d8 : #e3e6e9; } }
            Rectangle { x: 200px; y: 108px; width: 560px; height: 560px; background: white; drop-shadow-blur: 8px; drop-shadow-color: #00000020;
                Text { x: 54px; y: 42px; text: root.heading; font-size: 30px; font-weight: 700; color: #1d2a24; }
                Lines { x: 54px; y: 100px; width: 450px; height: 300px;
                    widths: root.variant == 0 ? [1, 0.96, 0.99, 0.92, 0.4, 0, 1, 0.97, 0.94, 0.7] : root.variant == 1 ? [1, 0.95, 0.35] : [0.98, 1, 0.93, 0.97, 0.99, 0.55, 0, 0.96, 1, 0.95, 0.98, 0.9, 0.2]; }
            }
        }

        if root.kind == Kind.web: Rectangle {
            background: white;
            Bar { title: root.heading; tone: #40516b; }
            Rectangle { y: 34px; height: 44px; background: #eef1f5;
                Rectangle { x: 110px; width: 620px; height: 28px; border-radius: 14px; background: white; border-width: 1px; border-color: #cdd4dc; } }
            Rectangle { y: 78px; height: 150px; background: root.variant == 0 ? @linear-gradient(120deg, #17594a 0%, #3fa088 100%) : @linear-gradient(120deg, #7a3b12 0%, #dd8a3c 100%);
                Text { x: 60px; text: root.heading; font-size: 40px; font-weight: 700; color: white; } }
            Lines { x: 60px; y: 262px; width: 520px; height: 300px; widths: [1, 0.96, 0.98, 0.9, 0.95, 0.45, 0, 1, 0.94, 0.97, 0.6]; }
            Rectangle { x: 640px; y: 262px; width: 250px; height: 170px; border-radius: 8px; background: root.variant == 0 ? #bfe0d5 : #f3d3b3;
                Rectangle { width: 90px; height: 90px; border-radius: 45px; background: root.variant == 0 ? #3fa088 : #dd8a3c; } }
            Lines { x: 640px; y: 456px; width: 250px; height: 60px; widths: [0.9, 0.6]; }
        }

        if root.kind == Kind.sheet: Rectangle {
            background: white;
            Bar { title: root.heading + " – Tables"; tone: #7a4a93; }
            for row in 20: Rectangle { x: 0px; y: 70px + row * 27px; width: 100%; height: 1px; background: #dadfe4; }
            for column in 9: Rectangle { x: 50px + column * 104px; y: 70px; width: 1px; height: 540px; background: #dadfe4; }
            for row in 12: Rectangle { x: 0px; y: 70px + row * 27px;
                for column in 4: Rectangle { x: 64px + column * 104px; y: 10px; width: 30px + mod(row * 17 + column * 29, 46) * 1px; height: 7px; border-radius: 3px; background: row == 0 ? #7a4a93 : #9aa3ad; } }
            Rectangle { x: 520px; y: 130px; width: 370px; height: 260px; background: white; border-width: 1px; border-color: #cbd2d9;
                for value[index] in [0.35, 0.6, 0.45, 0.85, 0.7]: Rectangle { x: 34px + index * 64px; y: 236px - self.height; width: 40px; height: value * 200px; background: #9b6cb5; } }
        }

        if root.kind == Kind.code: Rectangle {
            background: #1f2430;
            Bar { title: root.heading + " – Code"; tone: #151922; }
            Rectangle { x: 0px; y: 34px; width: 170px; height: 566px; background: #191d27;
                Lines { x: 22px; y: 26px; width: 120px; height: 200px; gap: 26px; tone: #8d97ab; widths: [0.7, 0.9, 0.6, 0.8, 0.5]; } }
            for line[index] in [{ x: 0, w: 210, c: #e2a65b }, { x: 1, w: 320, c: #89b4e8 }, { x: 1, w: 260, c: #b5c0d3 }, { x: 2, w: 350, c: #8fcf9d }, { x: 2, w: 190, c: #b5c0d3 }, { x: 1, w: 90, c: #e2a65b }, { x: 0, w: 30, c: #b5c0d3 }, { x: 0, w: 0, c: #b5c0d3 }, { x: 0, w: 240, c: #e2a65b }, { x: 1, w: 410, c: #8fcf9d }, { x: 1, w: 300, c: #89b4e8 }, { x: 2, w: 220, c: #b5c0d3 }]:
                Rectangle { x: 206px + line.x * 34px; y: 66px + index * 32px; width: line.w * 1px; height: 9px; border-radius: 4px; background: line.c; }
        }

        if root.kind == Kind.paint: Rectangle {
            background: #cfd6dd;
            Bar { title: root.heading + " – Draw"; tone: #a3473a; }
            Rectangle { x: 16px; y: 54px; width: 46px; height: 330px; border-radius: 6px; background: #f3f5f7;
                for tint[index] in [#c0392b, #d98324, #e8c33b, #3f8f5b, #2f6fb0, #7a4a93]: Rectangle { x: 9px; y: 12px + index * 52px; width: 28px; height: 28px; border-radius: 14px; background: tint; } }
            Rectangle { x: 86px; y: 54px; width: 846px; height: 520px; background: #bfe3f5; clip: true;
                Rectangle { x: 640px; y: 50px; width: 110px; height: 110px; border-radius: 55px; background: #f7d154; }
                Rectangle { x: -80px; y: 330px; width: 640px; height: 420px; border-radius: 210px; background: #6fae62; }
                Rectangle { x: 380px; y: 370px; width: 700px; height: 420px; border-radius: 210px; background: #4f9152; }
                Rectangle { x: 270px; y: 260px; width: 130px; height: 120px; background: #d9775a; }
                Rectangle { x: 318px; y: 318px; width: 34px; height: 62px; background: #6b3a2a; } }
        }

        if root.kind == Kind.game: Rectangle {
            background: #1b1440;
            for i in 40: Rectangle { x: mod(i * 173, 950) * 1px; y: mod(i * 97, 420) * 1px; width: 3px; height: 3px; background: #8f86d6; }
            Rectangle { x: 0px; y: 480px; width: 100%; height: 120px; background: #3b2f86; }
            for i in 5: Rectangle { x: 120px + i * 170px; y: 480px - self.height; width: 90px; height: 50px + mod(i * 53, 110) * 1px; background: #6a5be0; }
            Rectangle { x: 330px; y: 372px; width: 44px; height: 44px; border-radius: 10px; background: #ffb53e; }
            Text { x: 30px; y: 22px; text: "SCORE 1,240"; color: white; font-size: 26px; font-weight: 700; }
        }

        if root.kind == Kind.maths: Rectangle {
            background: #fdfcf7;
            Bar { title: root.heading; tone: #1f5f8b; }
            for i in 23: Rectangle { x: 0px; y: 34px + i * 26px; width: 100%; height: 1px; background: #dfe8ef; }
            for i in 37: Rectangle { x: i * 26px; y: 34px; width: 1px; height: 566px; background: #dfe8ef; }
            Rectangle { x: 0px; y: 346px; width: 100%; height: 2px; background: #55616c; }
            Rectangle { x: 468px; y: 34px; width: 2px; height: 566px; background: #55616c; }
            for i in 60: Rectangle { property <float> t: (i - 30) / 7.5; x: 469px + self.t * 78px; y: 347px - (self.t * self.t * 26 - 90) * 1px; width: 7px; height: 7px; border-radius: 4px; background: #c0392b; }
            Text { x: 40px; y: 60px; text: "y = x² − 3.5"; font-size: 30px; color: #1f5f8b; font-weight: 600; }
        }

        if root.kind == Kind.desktop: Rectangle {
            background: @linear-gradient(160deg, #2f5d7c 0%, #6fa6b8 100%);
            for i in 5: Rectangle { x: 26px; y: 26px + i * 92px; width: 54px; height: 54px; border-radius: 8px; background: #ffffff40; }
            Rectangle { x: 0px; y: 560px; width: 100%; height: 40px; background: #12283680; }
        }
    }
}

/// Draws one simulated screen and hands it over as a picture.
pub fn draw(
    stage: &Stage,
    kind: Kind,
    heading: &str,
    variant: i32,
) -> Result<Image, PlatformError> {
    let screen = Screen::new()?;
    screen.set_kind(kind);
    screen.set_heading(heading.into());
    screen.set_variant(variant);
    let picture = stage.show(&screen, 960.0, 600.0, 0.667)?.picture()?;
    screen.hide()?;
    Ok(Image::from_rgba8(picture))
}
