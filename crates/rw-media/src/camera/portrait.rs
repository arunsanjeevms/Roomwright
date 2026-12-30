//! Somebody in front of a camera who doesn't exist: a simple drawing that breathes,
//! looks around and blinks. The practice class and the guide show nobody real.

use std::{
    thread,
    time::{Duration, Instant},
};

use super::{Camera, CameraError};
use crate::Frame;

const PACE: Duration = Duration::from_millis(100);
/// Everything is laid out for a picture of this size and drawn in any other.
const LAID_OUT: (f32, f32) = (640.0, 480.0);

type Colour = [u8; 3];

const WALLS: [Colour; 6] = [
    [222, 231, 236],
    [236, 229, 214],
    [220, 233, 221],
    [233, 224, 236],
    [240, 225, 217],
    [214, 226, 240],
];
const SKINS: [Colour; 6] = [
    [244, 212, 186],
    [226, 184, 150],
    [201, 152, 115],
    [165, 114, 80],
    [124, 82, 58],
    [106, 70, 51],
];
const HAIRS: [Colour; 5] =
    [[38, 32, 32], [74, 50, 38], [128, 74, 42], [196, 152, 88], [60, 62, 74]];
const SHIRTS: [Colour; 6] =
    [[38, 101, 176], [30, 126, 84], [198, 94, 24], [186, 52, 56], [96, 78, 158], [70, 84, 98]];
const DARK: Colour = [40, 36, 40];
const PALE: Colour = [250, 250, 248];
const WOOD: Colour = [170, 130, 92];
const LEAF: Colour = [88, 146, 96];
const SKY: Colour = [186, 217, 240];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hair {
    Short,
    Long,
    Curls,
    Bun,
}

#[derive(Clone, Copy)]
enum Behind {
    Shelf,
    Window,
    Poster,
    Plant,
}

#[derive(Clone)]
pub struct Portrait {
    wall: Colour,
    skin: Colour,
    hair: Colour,
    shirt: Colour,
    style: Hair,
    behind: Behind,
    has_glasses: bool,
    has_headset: bool,
    /// Nobody moves in step with somebody else.
    lag: f32,
    size: (u32, u32),
}

/// What moves, in steps large enough to be seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pose {
    sway: i32,
    nod: i32,
    look: i32,
    is_blinking: bool,
}

impl Portrait {
    /// The same number always gives the same person.
    pub fn new(seed: u32, width: u32, height: u32) -> Self {
        // Neighbouring numbers should have little in common.
        let mut rest = u64::from(seed).wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut pick = |many: usize| {
            rest = (rest ^ (rest >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            (rest >> 33) as usize % many
        };
        Self {
            wall: WALLS[pick(WALLS.len())],
            skin: SKINS[pick(SKINS.len())],
            hair: HAIRS[pick(HAIRS.len())],
            shirt: SHIRTS[pick(SHIRTS.len())],
            style: [Hair::Short, Hair::Long, Hair::Curls, Hair::Bun][pick(4)],
            behind: [Behind::Shelf, Behind::Window, Behind::Poster, Behind::Plant][pick(4)],
            has_glasses: pick(4) == 0,
            has_headset: pick(4) == 0,
            lag: pick(1000) as f32 / 50.0,
            size: (width.max(1), height.max(1)),
        }
    }

    fn pose(&self, at: Duration) -> Pose {
        let time = at.as_secs_f32() + self.lag;
        let step = |speed: f32, far: f32| ((time * speed).sin() * far).round() as i32;
        Pose {
            sway: 2 * step(0.45, 7.0),
            nod: 2 * step(0.8, 1.6),
            look: 2 * step(0.35, 2.4),
            is_blinking: time % 3.7 < 0.2,
        }
    }

    /// What the camera sees so long after it was switched on.
    pub fn at(&self, at: Duration) -> Frame {
        self.draw(self.pose(at))
    }

    fn draw(&self, pose: Pose) -> Frame {
        let mut paper = Paper::new(self.size, self.wall);
        self.draw_behind(&mut paper);

        let (x, y) = (320.0 + pose.sway as f32, 224.0 + pose.nod as f32);
        let body = 320.0 + pose.sway as f32 * 0.4;
        match self.style {
            Hair::Long => paper.fill(self.hair, rounded(x, y + 48.0, 106.0, 140.0, 96.0)),
            Hair::Bun => paper.fill(self.hair, ellipse(x, y - 126.0, 40.0, 36.0)),
            Hair::Short | Hair::Curls => {}
        }
        paper.fill(self.shirt, rounded(body, 510.0, 176.0, 146.0, 96.0));
        paper.fill(self.skin, ellipse(body, 372.0, 54.0, 32.0));
        paper.fill(shade(self.skin, 0.86), rounded((x + body) / 2.0, 336.0, 34.0, 44.0, 20.0));

        for side in [-1.0, 1.0] {
            paper.fill(shade(self.skin, 0.93), ellipse(x + side * 88.0, y + 12.0, 15.0, 22.0));
        }
        paper.fill(self.skin, ellipse(x, y, 88.0, 108.0));
        if self.style == Hair::Curls {
            for step in 0..9 {
                let angle = (200.0 + step as f32 * 17.5).to_radians();
                let (across, down) = (angle.cos() * 88.0, angle.sin() * 96.0);
                paper.fill(self.hair, ellipse(x + across, y - 8.0 + down, 30.0, 29.0));
            }
        } else {
            let (whole, face) =
                (ellipse(x, y - 4.0, 95.0, 114.0), ellipse(x + 14.0, y + 50.0, 92.0, 108.0));
            let above = Shape::new(whole.bounds, move |x, y| {
                (whole.distance)(x, y).max(-(face.distance)(x, y))
            });
            paper.fill(self.hair, above);
        }
        self.draw_face(&mut paper, (x, y), pose);
        if self.has_headset {
            let (whole, middle) = (ellipse(x, y - 2.0, 106.0, 124.0), y + 4.0);
            let band = Shape::new(whole.bounds, move |x, y| {
                ((whole.distance)(x, y) + 5.0).abs().max(y - middle + 5.0) - 5.0
            });
            paper.fill(DARK, band);
            for side in [-1.0, 1.0] {
                paper.fill(DARK, rounded(x + side * 99.0, y + 14.0, 14.0, 30.0, 12.0));
            }
        }
        paper.frame
    }

    fn draw_face(&self, paper: &mut Paper, (x, y): (f32, f32), pose: Pose) {
        let look = pose.look as f32;
        for side in [-1.0, 1.0] {
            let eye = x + side * 34.0 + look;
            paper.fill(
                shade(self.hair, 0.9),
                line((eye - 13.0, y - 22.0), (eye + 13.0, y - 23.0), 3.0),
            );
            if pose.is_blinking {
                paper.fill(DARK, line((eye - 9.0, y + 8.0), (eye + 9.0, y + 8.0), 2.0));
            } else {
                paper.fill(DARK, ellipse(eye, y + 6.0, 8.0, 10.5));
                paper.fill(PALE, ellipse(eye + 2.5, y + 2.0, 2.6, 2.6));
            }
            if self.has_glasses {
                let glass = rounded(eye, y + 6.0, 26.0, 21.0, 14.0);
                let rim = Shape::new(glass.bounds, move |x, y| {
                    ((glass.distance)(x, y) + 2.0).abs() - 2.0
                });
                paper.fill(DARK, rim);
            }
        }
        if self.has_glasses {
            paper.fill(DARK, line((x + look - 9.0, y + 3.0), (x + look + 9.0, y + 3.0), 2.0));
        }
        let nose = x + look * 1.3;
        paper
            .fill(shade(self.skin, 0.8), line((nose - 5.0, y + 36.0), (nose + 5.0, y + 36.0), 2.6));
        let ring = ellipse(x + look, y + 34.0, 32.0, 32.0);
        let smile = Shape::new(ring.bounds, move |x, down| {
            ((ring.distance)(x, down).abs() - 3.0).max(y + 53.0 - down)
        });
        paper.fill(shade(self.skin, 0.55), smile);
    }

    fn draw_behind(&self, paper: &mut Paper) {
        let frame = shade(self.wall, 0.8);
        match self.behind {
            Behind::Shelf => {
                for (row, top) in [70.0, 190.0].into_iter().enumerate() {
                    for book in 0..7 {
                        let height = 26.0 + ((book * 5 + row * 3) % 4) as f32 * 4.0;
                        let left = 452.0 + book as f32 * 23.0;
                        let colour = shade(SHIRTS[(book + row * 2) % SHIRTS.len()], 1.25);
                        paper.fill(colour, rounded(left, top - height, 9.5, height, 2.0));
                    }
                    paper.fill(WOOD, rounded(530.0, top + 5.0, 96.0, 5.0, 2.0));
                }
            }
            Behind::Window => {
                paper.fill(PALE, rounded(108.0, 140.0, 92.0, 112.0, 6.0));
                paper.fill(SKY, rounded(108.0, 140.0, 82.0, 102.0, 3.0));
                paper.fill(PALE, rounded(108.0, 140.0, 4.0, 104.0, 1.0));
                paper.fill(PALE, rounded(108.0, 140.0, 84.0, 4.0, 1.0));
            }
            Behind::Poster => {
                paper.fill(frame, rounded(530.0, 132.0, 78.0, 92.0, 4.0));
                paper.fill(PALE, rounded(530.0, 132.0, 71.0, 85.0, 2.0));
                paper.fill(self.shirt, ellipse(530.0, 112.0, 34.0, 34.0));
                for (row, width) in [44.0, 30.0].into_iter().enumerate() {
                    let y = 172.0 + row as f32 * 18.0;
                    paper.fill(frame, rounded(530.0, y, width, 4.0, 3.0));
                }
            }
            Behind::Plant => {
                for (across, top) in [(-52.0, 250.0), (-24.0, 205.0), (6.0, 190.0), (38.0, 232.0)] {
                    paper.fill(LEAF, line((92.0, 372.0), (92.0 + across, top), 13.0));
                }
                paper.fill(WOOD, rounded(92.0, 412.0, 44.0, 46.0, 10.0));
            }
        }
    }
}

/// Something to be filled: where it can be at all, and how far a point is from its edge,
/// negative inside.
struct Shape<D> {
    bounds: (f32, f32, f32, f32),
    distance: D,
}

impl<D: Fn(f32, f32) -> f32> Shape<D> {
    fn new(bounds: (f32, f32, f32, f32), distance: D) -> Self {
        Self { bounds, distance }
    }
}

fn ellipse(x: f32, y: f32, wide: f32, high: f32) -> Shape<impl Fn(f32, f32) -> f32 + Copy> {
    let bounds = (x - wide, y - high, x + wide, y + high);
    Shape::new(bounds, move |px: f32, py: f32| {
        (((px - x) / wide).hypot((py - y) / high) - 1.0) * wide.min(high)
    })
}

fn rounded(
    x: f32,
    y: f32,
    wide: f32,
    high: f32,
    corner: f32,
) -> Shape<impl Fn(f32, f32) -> f32 + Copy> {
    let bounds = (x - wide, y - high, x + wide, y + high);
    Shape::new(bounds, move |px: f32, py: f32| {
        let (dx, dy) = ((px - x).abs() - wide + corner, (py - y).abs() - high + corner);
        dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - corner
    })
}

/// A line with round ends, half as thick as `half` says.
fn line(from: (f32, f32), to: (f32, f32), half: f32) -> Shape<impl Fn(f32, f32) -> f32 + Copy> {
    let bounds = (
        from.0.min(to.0) - half,
        from.1.min(to.1) - half,
        from.0.max(to.0) + half,
        from.1.max(to.1) + half,
    );
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = (dx * dx + dy * dy).max(f32::EPSILON);
    Shape::new(bounds, move |px: f32, py: f32| {
        let along = (((px - from.0) * dx + (py - from.1) * dy) / length).clamp(0.0, 1.0);
        (px - from.0 - along * dx).hypot(py - from.1 - along * dy) - half
    })
}

fn shade(colour: Colour, much: f32) -> Colour {
    colour.map(|part| (f32::from(part) * much).min(255.0) as u8)
}

struct Paper {
    frame: Frame,
    scale: f32,
    /// Where the laid-out picture begins, which keeps its shape in any other.
    left: f32,
    top: f32,
}

impl Paper {
    fn new((width, height): (u32, u32), [red, green, blue]: Colour) -> Self {
        let pixels = [blue, green, red, 255].repeat(width as usize * height as usize);
        let scale = (width as f32 / LAID_OUT.0).max(height as f32 / LAID_OUT.1);
        let left = (LAID_OUT.0 - width as f32 / scale) / 2.0;
        let top = (LAID_OUT.1 - height as f32 / scale) / 2.0;
        Self { frame: Frame { width, height, pixels }, scale, left, top }
    }

    fn fill(&mut self, [red, green, blue]: Colour, shape: Shape<impl Fn(f32, f32) -> f32>) {
        let (left, top, right, bottom) = shape.bounds;
        let (width, height) = (self.frame.width as usize, self.frame.height as usize);
        let first = |at: f32, start: f32| ((at - start) * self.scale - 1.0).max(0.0) as usize;
        let last = |at: f32, start: f32| ((at - start) * self.scale + 2.0).max(0.0) as usize;
        let columns = first(left, self.left).min(width)..last(right, self.left).min(width);
        for row in first(top, self.top)..last(bottom, self.top).min(height) {
            let y = (row as f32 + 0.5) / self.scale + self.top;
            let line = &mut self.frame.pixels[row * width * 4..][..width * 4];
            for column in columns.clone() {
                let x = (column as f32 + 0.5) / self.scale + self.left;
                let cover = (0.5 - (shape.distance)(x, y) * self.scale).clamp(0.0, 1.0);
                if cover > 0.0 {
                    for (old, new) in line[column * 4..].iter_mut().zip([blue, green, red]) {
                        let mixed = f32::from(*old) + (f32::from(new) - f32::from(*old)) * cover;
                        *old = mixed.round() as u8;
                    }
                }
            }
        }
    }
}

/// A camera in front of which such a person sits.
pub struct PortraitCamera {
    portrait: Portrait,
    began: Instant,
    /// Most of the time nothing has moved.
    last: Option<(Pose, Frame)>,
}

impl PortraitCamera {
    pub fn new(portrait: Portrait) -> Self {
        Self { portrait, began: Instant::now(), last: None }
    }
}

impl Camera for PortraitCamera {
    fn picture(&mut self) -> Result<Frame, CameraError> {
        thread::sleep(PACE);
        let pose = self.portrait.pose(self.began.elapsed());
        if let Some((last, frame)) = &self.last
            && *last == pose
        {
            return Ok(frame.clone());
        }
        let frame = self.portrait.draw(pose);
        self.last = Some((pose, frame.clone()));
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn portrait(seed: u32) -> Portrait {
        Portrait::new(seed, 160, 120)
    }

    #[test]
    fn everyone_looks_different_and_stays_themselves() {
        let start = Duration::ZERO;
        let class: Vec<Frame> = (0..24).map(|seat| portrait(seat).at(start)).collect();
        for (seat, picture) in class.iter().enumerate() {
            assert_eq!(picture.size(), (160, 120));
            assert!(*picture == portrait(seat as u32).at(start));
            assert!(class[..seat].iter().all(|other| other != picture), "{seat}");
        }
    }

    #[test]
    fn they_move_and_blink_but_not_all_the_time() {
        let somebody = portrait(3);
        let poses: Vec<Pose> =
            (0..100).map(|step| somebody.pose(Duration::from_millis(step * 100))).collect();
        let moves = poses.windows(2).filter(|pair| pair[0] != pair[1]).count();
        assert!((10..60).contains(&moves), "{moves} movements in ten seconds");
        assert!(poses.iter().any(|pose| pose.is_blinking));
        assert!(poses.iter().filter(|pose| pose.is_blinking).count() < 15);
    }

    #[test]
    fn a_picture_has_the_same_middle_in_any_shape() {
        let at = Duration::from_secs(1);
        let skin = Portrait::new(5, 640, 480).skin;
        for (width, height) in [(640, 480), (640, 360), (320, 320), (1, 1)] {
            let picture = Portrait::new(5, width, height).at(at);
            assert_eq!(picture.pixels.len(), (width * height * 4) as usize);
            if width > 1 {
                // Between the eyes there is nothing but a face, a little above the middle.
                let row = (height / 2 - height / 12) as usize;
                let place = (row * width as usize + width as usize / 2) * 4;
                let pixel = &picture.pixels[place..place + 3];
                assert_eq!(pixel, [skin[2], skin[1], skin[0]], "{width}x{height}");
            }
        }
    }
}
